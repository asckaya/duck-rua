use crate::cli::LogFormat;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

#[derive(Clone)]
struct SharedFile(Arc<Mutex<std::fs::File>>);

impl Write for SharedFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().map_err(|_| std::io::Error::other("log file lock poisoned"))?.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().map_err(|_| std::io::Error::other("log file lock poisoned"))?.flush()
    }
}

impl<'a> fmt::MakeWriter<'a> for SharedFile {
    type Writer = SharedFile;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}
fn file_writer(path: &Path) -> Result<SharedFile, String> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("could not open log file {}: {e}", path.display()))?;
    Ok(SharedFile(Arc::new(Mutex::new(file))))
}
/// Initialise structured tracing on stderr and, when asked, the same stream appended to a file.
pub(crate) fn init(directive: &str, format: LogFormat, file: Option<&Path>) -> Result<(), String> {
    let filter = tracing_subscriber::EnvFilter::try_new(directive)
        .map_err(|e| format!("invalid log filter `{directive}`: {e}"))?;
    let teletype = std::io::stderr().is_terminal();
    let sink = match file {
        Some(path) => Some(file_writer(path)?),
        None => None,
    };
    let installed = match format {
        LogFormat::Text => {
            let screen = fmt::layer()
                .with_target(true)
                .with_ansi(teletype)
                .with_timer(fmt::time::SystemTime)
                .with_writer(std::io::stderr)
                .with_filter(filter.clone());
            let saved = sink.map(|writer| {
                fmt::layer()
                    .with_target(true)
                    .with_ansi(false)
                    .with_timer(fmt::time::SystemTime)
                    .with_writer(writer)
                    .with_filter(filter)
            });
            match saved {
                Some(saved) => tracing_subscriber::registry().with(screen).with(saved).try_init(),
                None => tracing_subscriber::registry().with(screen).try_init(),
            }
        }
        LogFormat::Json => {
            let screen = fmt::layer()
                .json()
                .with_timer(fmt::time::SystemTime)
                .with_writer(std::io::stderr)
                .with_filter(filter.clone());
            let saved = sink.map(|writer| {
                fmt::layer().json().with_timer(fmt::time::SystemTime).with_writer(writer).with_filter(filter)
            });
            match saved {
                Some(saved) => tracing_subscriber::registry().with(screen).with(saved).try_init(),
                None => tracing_subscriber::registry().with(screen).try_init(),
            }
        }
    };
    installed.map_err(|e| format!("could not start logging: {e}"))
}
