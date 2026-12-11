use std::{fmt, fs::OpenOptions, path::Path};

use tracing::{Event, Level, Subscriber};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{
    EnvFilter,
    fmt::{FmtContext, FormatEvent, FormatFields, format::Writer},
    layer::SubscriberExt,
    registry::LookupSpan,
    util::SubscriberInitExt,
};

/// Same line layout as the Python logger
/// (`%(asctime)s - %(name)s - %(levelname)s - %(message)s`), so existing
/// `app.log` contents and new lines look alike in `GET /logs/`.
struct PythonFormat;

impl<S, N> FormatEvent<S, N> for PythonFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        write!(
            writer,
            "{} - {} - {} - ",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f"),
            logger_name(meta.target()),
            level_name(meta.level()),
        )?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

fn logger_name(target: &str) -> &str {
    if target.starts_with("homelab_server") || target.starts_with("worker") {
        "media_app"
    } else {
        target
    }
}

fn level_name(level: &Level) -> &'static str {
    match *level {
        Level::ERROR => "ERROR",
        Level::WARN => "WARNING",
        Level::INFO => "INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

/// Logs to stderr and appends to `log_path`. Keep the returned guard alive for
/// the life of the process so buffered file writes are flushed.
pub fn init(log_path: &Path) -> anyhow::Result<WorkerGuard> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    let (file_writer, guard) = tracing_appender::non_blocking(file);
    // ONNX Runtime's own info/warning output is verbose and not actionable.
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,ort=error"));

    tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .event_format(PythonFormat)
                .with_ansi(false)
                .with_writer(std::io::stderr),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .event_format(PythonFormat)
                .with_ansi(false)
                .with_writer(file_writer),
        )
        .init();
    Ok(guard)
}
