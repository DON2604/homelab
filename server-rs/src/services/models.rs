use std::{
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};

pub const YUNET_URL: &str = "https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx";
pub const SFACE_URL: &str = "https://github.com/opencv/opencv_zoo/raw/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx";
pub const YUNET_FILE: &str = "face_detection_yunet_2023mar.onnx";
pub const SFACE_FILE: &str = "face_recognition_sface_2021dec.onnx";

pub const ONNXRUNTIME_VERSION: &str = "1.32.0";
#[cfg(windows)]
pub const ONNXRUNTIME_DYLIB: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
pub const ONNXRUNTIME_DYLIB: &str = "libonnxruntime.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
pub const ONNXRUNTIME_DYLIB: &str = "libonnxruntime.so";

/// Returns the ONNX Runtime shared library in `runtime_dir`, downloading the
/// official Microsoft release into it if missing (Windows and Linux on x64
/// or ARM64; elsewhere set `ORT_DYLIB_PATH`).
pub fn ensure_onnxruntime(runtime_dir: &Path) -> anyhow::Result<PathBuf> {
    let dylib = runtime_dir.join(ONNXRUNTIME_DYLIB);
    if dylib.exists() {
        return Ok(dylib);
    }
    let v = ONNXRUNTIME_VERSION;
    let archive = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => format!("onnxruntime-win-x64-{v}.zip"),
        ("windows", "aarch64") => format!("onnxruntime-win-arm64-{v}.zip"),
        ("linux", "x86_64") => format!("onnxruntime-linux-x64-{v}.tgz"),
        ("linux", "aarch64") => format!("onnxruntime-linux-aarch64-{v}.tgz"),
        _ => bail!(
            "{} not found; install ONNX Runtime {v}+ and set ORT_DYLIB_PATH",
            dylib.display()
        ),
    };
    let url = format!("https://github.com/microsoft/onnxruntime/releases/download/v{v}/{archive}");
    let archive_path = runtime_dir.join(&archive);
    download_to(&url, &archive_path)?;
    let result = extract_files(&archive_path, runtime_dir, |path| {
        path.contains("/lib/") && (path.ends_with(".dll") || path.contains(".so"))
    });
    let _ = fs::remove_file(&archive_path);
    result.context("extracting ONNX Runtime")?;

    // Linux archives ship `libonnxruntime.so` as a symlink to the versioned file.
    let versioned = runtime_dir.join(format!("{ONNXRUNTIME_DYLIB}.{v}"));
    if !dylib.exists() && versioned.exists() {
        fs::copy(&versioned, &dylib)?;
    }
    if !dylib.exists() {
        bail!("{ONNXRUNTIME_DYLIB} was not found in the ONNX Runtime archive");
    }
    tracing::info!("Installed ONNX Runtime {v} to {}", runtime_dir.display());
    Ok(dylib)
}

/// Copies the regular files of a `.zip` or `.tgz` archive whose path
/// (with `/` separators) matches `wanted` into `dest_dir`, without their
/// directories.
pub fn extract_files(archive: &Path, dest_dir: &Path, wanted: impl Fn(&str) -> bool) -> anyhow::Result<()> {
    fs::create_dir_all(dest_dir)?;
    let extract = |name: &str, reader: &mut dyn io::Read| -> anyhow::Result<()> {
        let file_name = name.rsplit('/').next().unwrap_or(name);
        let mut out = fs::File::create(dest_dir.join(file_name))?;
        io::copy(reader, &mut out)?;
        Ok(())
    };

    if archive.extension().is_some_and(|ext| ext == "zip") {
        let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name()?.replace('\\', "/");
            if entry.is_file() && wanted(&name) {
                extract(&name, &mut entry)?;
            }
        }
    } else {
        let gz = flate2::read::GzDecoder::new(fs::File::open(archive)?);
        let mut tar = tar::Archive::new(gz);
        for entry in tar.entries()? {
            let mut entry = entry?;
            let name = entry.path()?.to_string_lossy().replace('\\', "/");
            if entry.header().entry_type().is_file() && wanted(&name) {
                extract(&name, &mut entry)?;
            }
        }
    }
    Ok(())
}

pub struct ModelPaths {
    pub yunet: PathBuf,
    pub sface: PathBuf,
}

/// Downloads the YuNet and SFace models into `models_dir` if missing.
pub fn ensure_models_exist(models_dir: &Path) -> anyhow::Result<ModelPaths> {
    let paths = ModelPaths {
        yunet: models_dir.join(YUNET_FILE),
        sface: models_dir.join(SFACE_FILE),
    };
    download_file(YUNET_URL, &paths.yunet)?;
    download_file(SFACE_URL, &paths.sface)?;
    Ok(paths)
}

fn download_file(url: &str, dest: &Path) -> anyhow::Result<()> {
    if dest.exists() {
        return Ok(());
    }
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    tracing::info!("Downloading model {name} from {url}...");
    download_to(url, dest)?;
    tracing::info!("Successfully downloaded {name}");
    Ok(())
}

/// Downloads `url` to `dest` via a temporary `.part` file.
pub fn download_to(url: &str, dest: &Path) -> anyhow::Result<()> {
    tracing::info!("Downloading {url}...");
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut response = reqwest::blocking::Client::builder()
        .timeout(None)
        .build()?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .with_context(|| format!("downloading {url}"))?;
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    {
        let mut file = BufWriter::new(fs::File::create(&tmp)?);
        io::copy(&mut response, &mut file)?;
        file.flush()?;
    }
    fs::rename(&tmp, dest)?;
    Ok(())
}
