//! react-native-config's `/tmp/envfile`, which names the env file its build reads. The user's own is an ordinary part
//! of such a build: the build runs, and app reuse is off for it, since the file is no part of an app's key (`present`).
//! Anything else at the path, another user's file, a link or a folder, refuses the build, as it starts and again after
//! xcodebuild exits: `/tmp` is every user's, and that file would choose this build's environment. One written and
//! removed within a build is not seen.

use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Where react-native-config looks, at its canonical path.
pub const ENVFILE: &str = "/private/tmp/envfile";

/// Whether something is at `path`, or may be (it cannot be checked): no app is then served or stored.
pub(super) fn present(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Refuses while anything but a plain file of `uid`'s is at `path`, a link to nothing or a folder included, since its
/// owner can make it a file at any time, and while it cannot be checked, since a check whose input is unreadable
/// fails; the error is the refused build's `draftvm:` line.
// Such a build is refused, React Native or not, by design: telling a React Native build apart is the fragile part,
// which a brownfield app would slip past.
pub(super) fn check(path: &Path, uid: u32) -> Result<(), String> {
    refusal(path, uid, false)
}

/// `check` after xcodebuild exits, the start's having passed: another's file at `path` now appeared during the build
/// and may have chosen its env file, so the build is no pass; the error is the log's last line.
pub(super) fn during(path: &Path, uid: u32) -> Result<(), String> {
    refusal(path, uid, true)
}

/// The one reading and the one sentence of both checks, `after` the build or before it.
fn refusal(path: &Path, uid: u32, after: bool) -> Result<(), String> {
    let (seen, verdict) = if after {
        (
            "appeared during the build",
            "may have read another user's env file and is no pass",
        )
    } else {
        ("exists", "is refused")
    };
    let found = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_file() && m.uid() == uid => return Ok(()),
        Ok(m) => format!("{} {seen}, owned by uid {}", path.display(), m.uid()),
        Err(e) => format!(
            "{} cannot be checked{} ({e})",
            path.display(),
            if after { " after the build" } else { "" }
        ),
    };
    Err(format!(
        "{found}: react-native-config reads the env file it names before ENVFILE, and it is no plain file of yours, \
         so the build {verdict}, off (envfile_refused), a build without react-native-config too; \
         its owner deletes it (`ls -l` names the owner); a build \
         names its env file with ENVFILE"
    ))
}
