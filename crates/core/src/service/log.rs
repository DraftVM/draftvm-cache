//! The service's log file and its line format.

use super::unix_ms;
use crate::lock;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Mutex;

/// The service's one log: a line per non-routine event (start, a dropped value, an error answered, a `Get` or `Put`
/// call, the latency summary), never one per RPC.
pub(crate) struct Log {
    file: Option<Mutex<fs::File>>,
}

impl Log {
    pub(crate) fn stderr() -> Log {
        Log { file: None }
    }

    /// Appends to `path`, created if missing.
    pub(crate) fn file(path: &Path) -> io::Result<Log> {
        let f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        Ok(Log {
            file: Some(Mutex::new(f)),
        })
    }

    /// One line, prefixed with the Unix time in milliseconds. A failed write is dropped: logging never fails an RPC.
    pub(crate) fn line(&self, msg: &str) {
        let line = format!("{} cas: {msg}\n", unix_ms());
        let _ = match &self.file {
            Some(f) => lock(f).write_all(line.as_bytes()),
            None => io::stderr().write_all(line.as_bytes()),
        };
    }
}
