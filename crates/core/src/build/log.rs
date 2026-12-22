//! The build's log (`LOG`): xcodebuild's output streamed into it, the runner's `draftvm:` lines appended, and the
//! remarks read back from it.

use super::Remarks;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// One `draftvm:` line appended to the build's log, where the agent reads why a build was slow or uncached.
pub(super) fn note(log: &Path, msg: &str) -> io::Result<()> {
    let mut f = OpenOptions::new().append(true).open(log)?;
    writeln!(f, "draftvm: {msg}")
}

pub(super) fn copy(from: &mut impl Read, log: &mut fs::File, echo: bool) -> io::Result<()> {
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        log.write_all(&buf[..n])?;
        if echo {
            io::stdout().write_all(&buf[..n])?;
        }
    }
}

/// Where the next run's output starts: the log's length now, after a `note` line.
pub(super) fn end(log: &Path) -> io::Result<u64> {
    Ok(fs::metadata(log)?.len())
}

/// The log from byte `from` on, `end`'s value before a run: that run's part, and what was noted after it.
pub(super) fn read_from(log: &Path, from: u64) -> io::Result<String> {
    let mut f = fs::File::open(log)?;
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The remarks of the run whose part of the log starts at `from`: a build that ran more than once reports its last
/// run's, never those of the failed run before it.
pub(super) fn count_remarks(log: &Path, from: u64) -> io::Result<Remarks> {
    let text = read_from(log, from)?;
    let n = |remark: &str| text.lines().filter(|l| l.trim() == remark).count() as u32;
    Ok(Remarks {
        hits: n("Cache hit"),
        misses: n("Cache miss"),
    })
}
