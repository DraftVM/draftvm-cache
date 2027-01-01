//! The build's log (`LOG`): xcodebuild's output streamed into it, the runner's `draftvm:` lines appended, and the
//! remarks read back from it.

use super::Remarks;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The log, a regular file or an error: a script can leave a FIFO at its name, which an open would wait on for ever.
fn opened(log: &Path, options: &mut OpenOptions) -> io::Result<fs::File> {
    let f = options
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(log)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("the build's log is no longer a file"));
    }
    Ok(f)
}

/// The log opened for a run, empty unless it is to `append`. What an earlier build's script left at its name is out of
/// the way first, a folder too, and a log it closed is opened up: the tree is kept, so either would fail each later build in it.
pub(super) fn start(log: &Path, append: bool) -> io::Result<fs::File> {
    match fs::symlink_metadata(log) {
        Ok(m) if m.is_dir() => clear_folder(log)?,
        Ok(m) if !m.is_file() => fs::remove_file(log)?,
        Ok(m) if m.mode() & 0o600 != 0o600 => {
            fs::set_permissions(log, Permissions::from_mode(0o600))?;
        }
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.create(true).write(true);
    opened(log, options.append(append).truncate(!append))
}

/// A folder at the log's name moved aside by one rename, then deleted as far as it lets itself be: a rename beside it asks
/// nothing of what it holds and follows no link, so nothing in it, closed or too deep, fails a build. What cannot be
/// deleted stays there until the kept tree goes.
fn clear_folder(log: &Path) -> io::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.unwrap_or_default().as_nanos();
    let aside = log.with_file_name(format!("log-aside-{}-{nanos}", std::process::id()));
    fs::rename(log, &aside)?;
    // What stays is out of the log's way.
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

/// One `draftvm:` line appended to the build's log, where the agent reads why a build was slow or uncached.
pub(super) fn note(log: &Path, msg: &str) -> io::Result<()> {
    let mut f = opened(log, OpenOptions::new().append(true))?;
    writeln!(f, "draftvm: {msg}")
}

/// The most of a tree's log that is kept from its start: a script can print without end, and the reads below take the log
/// whole. Past it, the end of each run is kept too, where a failed one says why.
const KEEP: usize = 256 << 20;
const KEEP_END: usize = 4 << 20;

pub(super) fn copy(from: &mut impl Read, log: &mut fs::File, echo: bool) -> io::Result<()> {
    copy_up_to(from, log, echo, KEEP, KEEP_END)
}

fn copy_up_to(
    from: &mut impl Read,
    log: &mut fs::File,
    echo: bool,
    keep: usize,
    keep_end: usize,
) -> io::Result<()> {
    let held = usize::try_from(log.metadata()?.len()).unwrap_or(usize::MAX);
    let mut end = End {
        room: keep.saturating_sub(held),
        keep: keep_end,
        last: Vec::new(),
        cut: false,
    };
    let copied = each_chunk(from, |chunk| {
        end.take(chunk, log)?;
        if echo {
            io::stdout().write_all(chunk)?;
        }
        Ok(())
    });
    end.finish(log).and(copied)
}

fn each_chunk(
    from: &mut impl Read,
    mut take: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut buf = vec![0; 64 * 1024];
    loop {
        match from.read(&mut buf)? {
            0 => return Ok(()),
            n => take(&buf[..n])?,
        }
    }
}

/// One run's part of a log: written as it comes while there is room, then its last `keep` bytes held for its end.
struct End {
    room: usize,
    keep: usize,
    last: Vec<u8>,
    cut: bool,
}

impl End {
    fn take(&mut self, chunk: &[u8], log: &mut fs::File) -> io::Result<()> {
        let (now, later) = chunk.split_at(chunk.len().min(self.room));
        self.room -= now.len();
        self.last.extend_from_slice(later);
        // At twice what is kept, so that each byte is moved once.
        if self.last.len() >= 2 * self.keep {
            self.drop_older();
        }
        log.write_all(now)
    }

    fn drop_older(&mut self) {
        let older = self.last.len().saturating_sub(self.keep);
        self.cut |= older > 0;
        self.last.drain(..older);
    }

    fn finish(mut self, log: &mut fs::File) -> io::Result<()> {
        self.drop_older();
        if self.cut {
            writeln!(
                log,
                "\ndraftvm: the log is cut here, its last {} bytes below",
                self.last.len()
            )?;
        }
        log.write_all(&self.last)
    }
}

/// Where the next run's output starts: the log's length now, after a `note` line.
pub(super) fn end(log: &Path) -> io::Result<u64> {
    Ok(fs::metadata(log)?.len())
}

/// The log from byte `from` on, `end`'s value before a run: that run's part, and what was noted after it.
pub(super) fn read_from(log: &Path, from: u64) -> io::Result<String> {
    let mut f = opened(log, OpenOptions::new().read(true))?;
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    // Taken over, not copied, when it is UTF-8: a log can be `KEEP` long.
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever a script left at the log's name, a folder with files, a closed one, one too deep
    /// for a path, or a FIFO nobody reads, the next run's log is a new file there, and what a link pointed to stays; a log that is a file is emptied, or added to, a
    /// closed one too.
    #[test]
    fn what_a_script_left_in_the_logs_place_stops_no_later_build() {
        let dir = crate::tests::temp("build-log-place");
        fs::create_dir_all(&dir).unwrap();
        let [at, other] = ["log", "other"].map(|n| dir.join(n));
        let run = |append, text: &str| {
            start(&at, append)
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
            fs::read_to_string(&at).unwrap()
        };
        fs::create_dir_all(at.join("in/it")).unwrap();
        fs::write(at.join("in/file"), "").unwrap();
        assert_eq!(run(false, "one"), "one");
        assert_eq!(run(true, " two"), "one two");
        assert_eq!(run(false, "3"), "3");
        let close = |at: &Path| fs::set_permissions(at, Permissions::from_mode(0o0)).unwrap();
        close(&at);
        assert_eq!(run(true, "4"), "34", "a closed log is added to");
        fs::remove_file(&at).unwrap();
        fs::create_dir_all(at.join("in/it")).unwrap();
        fs::write(at.join("in/it/file"), "").unwrap();
        [at.join("in/it"), at.join("in"), at.clone()]
            .iter()
            .for_each(|dir| close(dir));
        assert_eq!(run(false, "5"), "5", "closed folders");
        fs::remove_file(&at).unwrap();
        fs::create_dir(&at).unwrap();
        // Deeper than a path may be long: made from inside, each level by its own short name.
        let made = crate::one_spawn::status(
            std::process::Command::new("sh")
                .arg("-c")
                .arg(r#"cd "$1" && n=$(printf %0200d 0) && for i in $(seq 1 30); do mkdir "$n" && cd -P "$n" || exit 1; done"#)
                .arg("sh")
                .arg(&at),
        )
        .unwrap();
        assert!(made.success(), "the deep folder was not made");
        assert_eq!(run(false, "6"), "6", "a folder too deep for a path");
        fs::remove_file(&at).unwrap();
        crate::tests::sys::mkfifo(&at);
        assert_eq!(run(true, "four"), "four");
        fs::remove_file(&at).unwrap();
        fs::write(&other, "kept").unwrap();
        std::os::unix::fs::symlink(&other, &at).unwrap();
        assert_eq!(run(false, "five"), "five");
        assert_eq!(fs::read_to_string(&other).unwrap(), "kept");
    }

    /// A run that prints without end leaves the log's start, one line that says it was cut, and its own end, a second run
    /// after it too; one that passes the bound by less than what is kept of an end loses nothing.
    #[test]
    fn a_log_past_its_bound_keeps_its_start_and_each_runs_end() {
        let dir = crate::tests::temp("build-log-cut");
        fs::create_dir_all(&dir).unwrap();
        let at = dir.join("log");
        let run = |printed: &str| {
            let was = fs::read_to_string(&at).unwrap_or_default().len();
            let mut log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&at)
                .unwrap();
            copy_up_to(&mut printed.as_bytes(), &mut log, false, 100 << 10, 1 << 10).unwrap();
            read_from(&at, was as u64).unwrap()
        };
        let cut = "\ndraftvm: the log is cut here, its last 1024 bytes below\n";
        let noise = "x".repeat(300 << 10);
        let first = run(&format!("{noise}why one"));
        let (start, rest) = first.split_at(100 << 10);
        assert!(start.bytes().all(|b| b == b'x'));
        assert!(
            rest.starts_with(cut) && rest.ends_with("xwhy one"),
            "{rest}"
        );
        assert_eq!(rest.len(), cut.len() + 1024);
        let second = run(&format!("{noise}why two"));
        assert!(second.starts_with(cut) && second.ends_with("xwhy two"));
        assert_eq!(second.len(), cut.len() + 1024);
        assert_eq!(run("short"), "short");
    }
}
