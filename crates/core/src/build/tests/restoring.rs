//! What the runner's restore cases share (`touch.rs`, `mark.rs`): a checkout outside the rig's cache root holding the
//! project, the rig's build of it, and a header the last build read put back since with an older time.

use super::*;
use crate::apppack::testrepo::{build_db, file, put_back, HOUR};
use std::time::{Duration, SystemTime};

/// A checkout outside the rig's cache root (the rig's own is under it, which the filter leaves out), canonical as
/// `build.db` names files, holding the project.
pub(super) fn checkout(name: &str) -> PathBuf {
    let ws = scratch(&format!("{name}-ws")).canonicalize().unwrap();
    fs::create_dir_all(ws.join("Sample.xcodeproj")).unwrap();
    ws
}

/// The rig's build of the project in the folder `dir`.
pub(super) fn request_in(r: &Rig, dir: &Path) -> BuildRequest {
    let mut req = r.request(&[]);
    req.container = Container::Project(dir.join("Sample.xcodeproj"));
    req
}

/// A header at `path`, then the kept tree's database naming it as the last build's read, then the header restored with
/// other bytes and a time an hour before that build; returns it and when the database was written.
pub(super) fn restored(env: &Env, path: &Path) -> (PathBuf, SystemTime) {
    let header = file(path, "#define K 1\n");
    std::thread::sleep(Duration::from_millis(50));
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    let ended = SystemTime::now();
    std::thread::sleep(Duration::from_millis(50));
    put_back(&header, "#define K 2\n", ended - HOUR);
    (header, ended)
}
