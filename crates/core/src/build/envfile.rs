//! react-native-config's `/tmp/envfile`. Its Ruby, which runs inside a React Native app's native build, reads the
//! env file this file names before `ENVFILE` (`lugg/react-native-config` f29d1e70, `ios/ReactNativeConfig/ReadDotEnv.rb`
//! 29 to 31), and an app's scheme may write it in a pre-action, as the library's older instructions had it. Every
//! user can write `/private/tmp`, so one user could choose which `.env.*` another user's build reads.
//!
//! So whose file it is decides: the build user's own is that app's business and the build runs, its product
//! never kept as an app pack, since no key holds what the file chose; anyone else's refuses the build, after the wait
//! its caller gives it (`wait`; the `build` verb gives none). xcodebuild runs under a `Watch`, not between two looks:
//! another user's file can come and go within this build. One written and removed between two looks is not seen.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Where react-native-config looks, at its canonical path.
pub const ENVFILE: &str = "/private/tmp/envfile";

/// How often the path is looked at, waiting or building. One `lstat`; the file another build's pre-action writes
/// stays for that build's whole xcodebuild.
const LOOK: Duration = Duration::from_millis(100);

/// The path a build looks at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Place {
    pub(crate) path: PathBuf,
}

impl From<PathBuf> for Place {
    fn from(path: PathBuf) -> Place {
        Place { path }
    }
}

impl Place {
    /// What is not this build's own user's.
    fn anothers(&self, m: &fs::Metadata, uid: u32) -> Option<&'static str> {
        (m.uid() != uid).then_some("another user's")
    }
}

/// What a build may run beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    Nothing,
    /// The build user's own file: a regular one nobody else may write, under this one name.
    Own,
}

/// What is at `at` for a build of `uid`, never following a link; the error is what the refusal says of it. A path that
/// cannot be read is one, since a check whose input is unreadable fails.
fn look(at: &Place, uid: u32) -> Result<Seen, String> {
    let path = &at.path;
    let m = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Seen::Nothing),
        Err(e) => return Err(format!("{} cannot be checked ({e})", path.display())),
        Ok(m) => m,
    };
    let is = if let Some(is) = at.anothers(&m, uid) {
        is
    } else if !m.is_file() {
        "no regular file"
    } else if m.mode() & 0o022 != 0 {
        "writable by other users"
    } else if m.nlink() != 1 {
        "a file with a second name, which any user can give it"
    } else {
        return Ok(Seen::Own);
    };
    Err(format!("{} is {is} (uid {})", path.display(), m.uid()))
}

/// The refused build's `draftvm:` line, `during` xcodebuild or before it.
fn refusal(found: &str, during: bool) -> String {
    let (when, verdict) = match during {
        true => (
            " during the build",
            "may have read another user's env file and is no pass",
        ),
        false => ("", "is refused"),
    };
    format!(
        "{found}{when}: react-native-config reads the env file it names before ENVFILE, so this build {verdict}, off \
         (envfile_refused); build again once it is gone: another user's is its owner's to remove, \
         your own you delete; a build that names its env file with ENVFILE writes none"
    )
}

/// Whether a build of `uid` may start.
pub(super) fn check(at: &Place, uid: u32) -> Result<Seen, String> {
    look(at, uid).map_err(|found| refusal(&found, false))
}

/// Waits up to `limit` for a file that refuses the build to go, and answers the log's line when it waited: none for a
/// `limit` of zero, which waits for nothing. `check` refuses the build after it when the file stayed.
pub(super) async fn wait(at: &Place, uid: u32, limit: Duration) -> Option<String> {
    let anothers = || at.anothers(&at.path.symlink_metadata().ok()?, uid);
    let is = anothers()?;
    if limit.is_zero() {
        return None;
    }
    let since = Instant::now();
    while since.elapsed() < limit && anothers().is_some() {
        tokio::time::sleep(LOOK.min(limit)).await;
    }
    let waited = since.elapsed().as_secs_f64();
    Some(format!(
        "{} was {is}: waited {waited:.1} s for it to go",
        at.path.display()
    ))
}

/// The path watched while xcodebuild runs.
pub(super) struct Watch {
    end: Sender<()>,
    looks: JoinHandle<Result<Seen, String>>,
}

impl Watch {
    pub(super) fn start(at: Place, uid: u32) -> io::Result<Watch> {
        let (end, ended) = channel();
        let looks = std::thread::Builder::new()
            .name("envfile".into())
            .spawn(move || {
                let mut seen = Seen::Nothing;
                loop {
                    let last = ended.recv_timeout(LOOK) != Err(RecvTimeoutError::Timeout);
                    if look(&at, uid)? == Seen::Own {
                        seen = Seen::Own;
                    }
                    if last {
                        return Ok(seen);
                    }
                }
            })?;
        Ok(Watch { end, looks })
    }

    /// The last look, and what all of them saw; the error is the log's last line.
    pub(super) fn end(self) -> Result<Seen, String> {
        drop(self.end);
        let seen = self.looks.join();
        seen.unwrap_or_else(|_| Err("the envfile watch failed".into()))
            .map_err(|found| refusal(&found, true))
    }
}
