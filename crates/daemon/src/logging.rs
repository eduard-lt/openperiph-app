//! Logs go to a daily rolling file (7 kept). Debug builds also log to stderr.

use std::path::Path;

use anyhow::Result;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

pub fn init(logs_dir: &Path, config_level: &str) -> Result<()> {
    let env = std::env::var("OPENPERIPH_LOG").ok();
    let level: LevelFilter = env
        .as_deref()
        .unwrap_or(config_level)
        .parse()
        .unwrap_or(LevelFilter::WARN);

    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("openperiphd")
        .filename_suffix("log")
        .max_log_files(7)
        .build(logs_dir)?;

    let stderr = cfg!(debug_assertions)
        .then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr));

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(file)
                .with_ansi(false),
        )
        .with(stderr)
        .with(level)
        .init();

    // Release builds abort on panic; get the message into the log first.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
    Ok(())
}
