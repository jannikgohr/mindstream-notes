//! Log lines on standard error, where a service manager collects them.

use log::{Level, LevelFilter, Log, Metadata, Record};

struct Stderr;

impl Log for Stderr {
    /// Only this project's own lines. The socket library traces the request
    /// that carries the session token.
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.target().starts_with("mindstream") || metadata.level() == Level::Error
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{:5} {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

pub fn init(verbose: bool) {
    log::set_max_level(if verbose {
        LevelFilter::Info
    } else {
        LevelFilter::Error
    });
    let _ = log::set_logger(&Stderr);
}
