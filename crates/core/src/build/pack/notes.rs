//! The lines a build with its pack writes into the build's log, and echoes: why it built, what became of its product,
//! a pull from the store.

use super::super::log::note;
use std::path::PathBuf;

/// Lines for the build's log, written and echoed when flushed: `keep` flushes them before it lets go of the kept
/// tree, so they land in this build's log and not in the next build's, and the rest are flushed at the end.
pub(super) struct Notes {
    pub(super) lines: Vec<String>,
    pub(super) log: PathBuf,
    pub(super) echo: bool,
}

impl Notes {
    pub(super) fn push(&mut self, line: String) {
        self.lines.push(line);
    }

    pub(super) fn flush(&mut self) {
        for line in self.lines.drain(..) {
            // A line that cannot be written is still printed; the build's result stands.
            let _ = note(&self.log, &line);
            if self.echo {
                println!("draftvm: {line}");
            }
        }
    }
}
