//! Swift packages: a build takes the versions the project's `Package.resolved` pins and never asks the network for
//! others, so every build of a checkout has the same ones. A project that does not carry the file builds in Xcode, which
//! then chooses the versions, so it builds here too: without the two options that forbid that, with a line in the log,
//! and as no app pack, whose key would hold no version (`Lane::keep`).

use super::cut::beside;
use super::log::note;
use super::{BuildRequest, Container};
use crate::buildcache::Env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The options that forbid xcodebuild to choose a version.
pub(crate) const PINNED: [&str; 2] = [
    "-onlyUsePackageVersionsFromResolvedFile",
    "-disableAutomaticPackageResolution",
];

/// Beside the kept tree, which a killed build costs: the file as Xcode wrote it. Empty while a build runs in which Xcode
/// may write another, so a build that is stopped, however it ends, leaves none that would be taken for the project's.
const CHOSEN: &str = ".packages";

/// Where xcodebuild reads and writes the versions of `req`'s container.
fn resolved(req: &BuildRequest) -> PathBuf {
    let workspace = match &req.container {
        Container::Project(p) => p.join("project.xcworkspace"),
        Container::Workspace(p) => p.clone(),
    };
    workspace.join("xcshareddata/swiftpm/Package.resolved")
}

/// The file as it is now; none when the project carries none.
fn versions(req: &BuildRequest) -> io::Result<Option<Vec<u8>>> {
    match fs::read(resolved(req)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        file => file.map(Some),
    }
}

/// Whether the versions are Xcode's to choose: the project carries none, or the file is still the one Xcode wrote in an
/// earlier build of this kept tree. Pinned to that one, each build after the app gained a package would be refused,
/// for a file the project never carried.
pub(super) fn free(req: &BuildRequest, env: &Env) -> bool {
    let chosen = || fs::read(beside(&env.derived_data, CHOSEN));
    req.container.flag_and_path().1.is_dir()
        && match versions(req) {
            Ok(None) => true,
            Ok(Some(file)) => chosen().is_ok_and(|xcodes| xcodes.is_empty() || xcodes == file),
            // Xcode says what is wrong with one that cannot be read.
            Err(_) => false,
        }
}

/// Before a build: the file as a `free` one begins; none for a pinned one.
pub(super) fn before(req: &BuildRequest, env: &Env) -> io::Result<Option<Option<Vec<u8>>>> {
    if !free(req, env) {
        return Ok(None);
    }
    fs::write(beside(&env.derived_data, CHOSEN), "")?;
    versions(req).map(Some)
}

/// After a build that began with `before`: whether Xcode chose versions, kept as its own and said in `log`, before the
/// envfile's word there, which is read as the log's last line. For a project with no package from elsewhere it writes none.
pub(super) fn chosen(
    req: &BuildRequest,
    env: &Env,
    before: Option<Option<Vec<u8>>>,
    log: &Path,
) -> io::Result<bool> {
    let Some(before) = before else {
        return Ok(false);
    };
    let kept = beside(&env.derived_data, CHOSEN);
    let Some(now) = versions(req)? else {
        fs::remove_file(kept)?;
        return Ok(false);
    };
    fs::write(kept, &now)?;
    if before == Some(now) {
        return Ok(false);
    }
    let at = resolved(req);
    let from = req.container.flag_and_path().1.parent();
    let at = from.and_then(|d| at.strip_prefix(d).ok()).unwrap_or(&at);
    let said = format!(
        "the project came without {0}, so Xcode chose the versions of its Swift packages (\"Resolved source packages\" \
         above); commit that file so that every build has the same ones",
        at.display()
    );
    note(log, &said)?;
    Ok(true)
}
