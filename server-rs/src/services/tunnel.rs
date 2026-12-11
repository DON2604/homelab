//! Exposes the API to the internet through a Cloudflare or ngrok tunnel, by
//! running `cloudflared` or `ngrok` as a child process. Missing binaries are
//! downloaded into `DATA_DIR/bin` on first use.

use std::{
    collections::VecDeque,
    env,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::services::models;

const LOG_LINES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Cloudflare "quick tunnel": no account, random `trycloudflare.com` URL.
    CloudflareQuick,
    /// Named Cloudflare tunnel authenticated with a connector token.
    Cloudflare,
    Ngrok,
}

impl Provider {
    fn binary(self) -> &'static str {
        match self {
            Self::CloudflareQuick | Self::Cloudflare => "cloudflared",
            Self::Ngrok => "ngrok",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TunnelOptions {
    pub token: String,
    /// Cloudflare public hostname or ngrok static domain.
    pub domain: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelState {
    #[default]
    Stopped,
    Starting,
    Running,
    Failed,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TunnelStatus {
    pub state: TunnelState,
    pub provider: Option<Provider>,
    pub public_url: Option<String>,
    pub message: Option<String>,
    pub log: Vec<String>,
}

#[derive(Default)]
struct Inner {
    state: TunnelState,
    provider: Option<Provider>,
    public_url: Option<String>,
    message: Option<String>,
    log: VecDeque<String>,
    child: Option<Child>,
    /// Incremented on every start/stop so output from an old process is ignored.
    generation: u64,
}

pub struct TunnelManager {
    bin_dir: PathBuf,
    local_url: String,
    inner: Mutex<Inner>,
}

impl TunnelManager {
    pub fn new(bin_dir: PathBuf, port: u16) -> Arc<Self> {
        Arc::new(Self {
            bin_dir,
            local_url: format!("http://127.0.0.1:{port}"),
            inner: Mutex::default(),
        })
    }

    pub fn status(&self) -> TunnelStatus {
        let inner = self.inner.lock().unwrap();
        TunnelStatus {
            state: inner.state,
            provider: inner.provider,
            public_url: inner.public_url.clone(),
            message: inner.message.clone(),
            log: inner.log.iter().cloned().collect(),
        }
    }

    /// Stops any running tunnel and starts a new one in the background; poll
    /// `status()` for progress.
    pub fn start(self: &Arc<Self>, provider: Provider, options: TunnelOptions) {
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            kill(&mut inner);
            inner.generation += 1;
            inner.state = TunnelState::Starting;
            inner.provider = Some(provider);
            inner.public_url = None;
            inner.message = Some("Starting...".into());
            inner.log.clear();
            inner.generation
        };
        let this = self.clone();
        thread::spawn(move || {
            if let Err(err) = this.run(generation, provider, &options) {
                this.update(generation, |inner| {
                    inner.state = TunnelState::Failed;
                    inner.message = Some(format!("{err:#}"));
                });
            }
        });
    }

    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        kill(&mut inner);
        inner.generation += 1;
        inner.state = TunnelState::Stopped;
        inner.public_url = None;
        inner.message = None;
    }

    fn run(&self, generation: u64, provider: Provider, options: &TunnelOptions) -> anyhow::Result<()> {
        let program = self.find_or_install(generation, provider.binary())?;
        let mut cmd = Command::new(&program);
        match provider {
            Provider::CloudflareQuick => {
                cmd.args(["tunnel", "--no-autoupdate", "--url", &self.local_url]);
            }
            Provider::Cloudflare => {
                if options.token.is_empty() {
                    bail!("A Cloudflare tunnel token is required");
                }
                // The token is passed via the environment so it doesn't show up
                // in process listings.
                cmd.args(["tunnel", "--no-autoupdate", "run"])
                    .env("TUNNEL_TOKEN", &options.token);
            }
            Provider::Ngrok => {
                if options.token.is_empty() {
                    bail!("An ngrok authtoken is required");
                }
                // A dedicated config file, so a token in the user's own
                // ngrok.yml can't take precedence over the one entered here.
                let config = self.bin_dir.join("ngrok.yml");
                std::fs::write(&config, format!("version: \"2\"\nauthtoken: {}\n", options.token.trim()))?;
                cmd.args(["http", &self.local_url, "--log", "stdout", "--log-format", "json", "--config"])
                    .arg(&config);
                if !options.domain.is_empty() {
                    cmd.arg(format!("--url=https://{}", bare_host(&options.domain)));
                }
            }
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            // Fires when the spawning thread exits; that thread lives until the
            // child's pipes close, so this only triggers if the server dies.
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}", program.display()))?;
        #[cfg(windows)]
        kill_on_server_exit(&child);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            inner.child = Some(child);
            inner.message = Some("Connecting...".into());
        }
        tracing::info!("Started {} tunnel", provider.binary());

        // Readers finish when the process exits and closes its pipes.
        let fixed_url = (provider == Provider::Cloudflare && !options.domain.is_empty())
            .then(|| format!("https://{}", bare_host(&options.domain)));
        thread::scope(|scope| {
            for pipe in [stdout.map(|p| Box::new(p) as Box<dyn Read + Send>), stderr.map(|p| Box::new(p) as _)]
                .into_iter()
                .flatten()
            {
                let fixed_url = fixed_url.clone();
                scope.spawn(move || {
                    for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                        self.on_line(generation, provider, &line, fixed_url.as_deref());
                    }
                });
            }
        });

        self.update(generation, |inner| {
            let exit = inner.child.take().and_then(|mut c| c.wait().ok());
            inner.state = TunnelState::Failed;
            inner.public_url = None;
            if inner.message.is_none() || matches!(inner.message.as_deref(), Some("Connecting...")) {
                inner.message = Some(match exit {
                    Some(status) => format!("{} exited ({status}); see the log below", provider.binary()),
                    None => format!("{} exited; see the log below", provider.binary()),
                });
            }
        });
        tracing::warn!("{} tunnel stopped", provider.binary());
        Ok(())
    }

    fn on_line(&self, generation: u64, provider: Provider, line: &str, fixed_url: Option<&str>) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        self.update(generation, |inner| {
            if inner.log.len() == LOG_LINES {
                inner.log.pop_front();
            }
            inner.log.push_back(line.to_string());

            let url = match provider {
                Provider::CloudflareQuick => find_quick_tunnel_url(line),
                Provider::Cloudflare => line
                    .contains("Registered tunnel connection")
                    .then(|| fixed_url.unwrap_or("").to_string()),
                Provider::Ngrok => {
                    let json: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
                    if matches!(json["lvl"].as_str(), Some("eror" | "crit")) {
                        let err = json["err"].as_str().or(json["msg"].as_str()).unwrap_or(line);
                        inner.message = Some(err.to_string());
                    }
                    json["url"].as_str().filter(|u| u.starts_with("https://")).map(str::to_string)
                }
            };
            if let Some(url) = url {
                inner.state = TunnelState::Running;
                inner.message = None;
                if !url.is_empty() {
                    tracing::info!("Tunnel is live at {url}");
                    inner.public_url = Some(url);
                }
            }
        });
    }

    fn update(&self, generation: u64, f: impl FnOnce(&mut Inner)) {
        let mut inner = self.inner.lock().unwrap();
        if inner.generation == generation {
            f(&mut inner);
        }
    }

    /// The binary from `PATH`, or the copy in `bin_dir`, downloading it first
    /// if needed.
    fn find_or_install(&self, generation: u64, name: &str) -> anyhow::Result<PathBuf> {
        let file_name = format!("{name}{}", env::consts::EXE_SUFFIX);
        if let Some(path) = env::var_os("PATH")
            .iter()
            .flat_map(env::split_paths)
            .map(|dir| dir.join(&file_name))
            .find(|p| p.is_file())
        {
            return Ok(path);
        }
        let installed = self.bin_dir.join(&file_name);
        if installed.is_file() {
            return Ok(installed);
        }

        self.update(generation, |inner| {
            inner.message = Some(format!("Downloading {name} (first use only)..."));
        });
        let (os, arch) = match (env::consts::OS, env::consts::ARCH) {
            (os @ ("windows" | "linux"), "x86_64") => (os, "amd64"),
            (os @ ("windows" | "linux"), "aarch64") => (os, "arm64"),
            _ => bail!("Install {name} and make sure it is on PATH"),
        };
        if name == "cloudflared" {
            let url = format!(
                "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-{os}-{arch}{}",
                env::consts::EXE_SUFFIX
            );
            models::download_to(&url, &installed)?;
        } else {
            let ext = if os == "windows" { "zip" } else { "tgz" };
            let url = format!("https://bin.equinox.io/c/bNyj1mQVY4c/ngrok-v3-stable-{os}-{arch}.{ext}");
            let archive = self.bin_dir.join(format!("ngrok.{ext}"));
            models::download_to(&url, &archive)?;
            let result = models::extract_files(&archive, &self.bin_dir, |path| path.ends_with(&file_name));
            let _ = std::fs::remove_file(&archive);
            result?;
        }
        make_executable(&installed)?;
        if !installed.is_file() {
            bail!("{name} download did not contain {file_name}");
        }
        Ok(installed)
    }
}

/// Puts the child in a job object that the OS tears down, together with every
/// process in it, when the server exits for any reason.
#[cfg(windows)]
fn kill_on_server_exit(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as usize
    });
    if job != 0 {
        unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) };
    }
}

fn kill(inner: &mut Inner) {
    if let Some(mut child) = inner.child.take() {
        // Package-manager shims (e.g. Chocolatey's) run the real binary as a
        // child process, so the whole tree has to go.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &child.id().to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// `example.com` from `https://example.com/` or `example.com`.
fn bare_host(domain: &str) -> &str {
    let domain = domain.trim();
    let domain = domain.strip_prefix("https://").or(domain.strip_prefix("http://")).unwrap_or(domain);
    domain.trim_end_matches('/')
}

/// cloudflared prints the quick tunnel URL inside a box of `|` characters.
fn find_quick_tunnel_url(line: &str) -> Option<String> {
    line.split(|c: char| c.is_whitespace() || c == '|')
        .filter_map(|word| word.strip_prefix("https://"))
        .find(|host| host.ends_with(".trycloudflare.com") && *host != "api.trycloudflare.com")
        .map(|host| format!("https://{host}"))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quick_tunnel_url() {
        let line = "2026-12-11T10:00:00Z INF |  https://keep-manufacture-inclusive-browser.trycloudflare.com  |";
        assert_eq!(
            find_quick_tunnel_url(line).as_deref(),
            Some("https://keep-manufacture-inclusive-browser.trycloudflare.com")
        );
        assert_eq!(find_quick_tunnel_url("see https://www.cloudflare.com/website-terms/"), None);
        assert_eq!(find_quick_tunnel_url("POST https://api.trycloudflare.com"), None);
    }

    #[test]
    fn strips_scheme_from_domains() {
        assert_eq!(bare_host("https://photos.example.com/"), "photos.example.com");
        assert_eq!(bare_host(" my.ngrok-free.app "), "my.ngrok-free.app");
    }
}
