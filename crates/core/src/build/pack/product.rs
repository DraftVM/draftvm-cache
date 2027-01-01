//! Which `.app` is this build's product: the one in the configuration's products folder, and only when the build's
//! own build description makes the app there, or, when that description cannot be read, when the build changed it. A
//! kept tree holds what every earlier build left, and a setting can send this build's app elsewhere (a project's own
//! `CONFIGURATION_BUILD_DIR`, a scheme that builds no app, `install`, a build location set as a user default): an
//! `.app` the build does not make is another build's, never to be packed. An up-to-date build rewrites nothing, and
//! its description still makes the app in the folder: that is what tells it from a build that made its app elsewhere,
//! and why "the build before it was asked the same" is no evidence.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The settings that move the app out of `<kept tree>/Build/Products/<configuration>-iphonesimulator`, or make it no
/// `.app`, when the agent's arguments or xcconfig set them. The same in the environment moved nothing; `OBJROOT`,
/// `BUILD_ROOT`, `BUILT_PRODUCTS_DIR`, `SDKROOT`, `PLATFORM_NAME`, `DSTROOT` alone, the temp folders and `-sdk` moved
/// nothing either; `PRODUCT_NAME` and `WRAPPER_NAME` rename it in the folder, which `find` reads. Not a whole list (a
/// project's own settings move it too): `find` is the check.
pub(super) const MOVERS: [&str; 9] = [
    "SYMROOT",
    "BUILD_DIR",
    "CONFIGURATION_BUILD_DIR",
    "TARGET_BUILD_DIR",
    "CONFIGURATION",
    "EFFECTIVE_PLATFORM_NAME",
    "DEPLOYMENT_LOCATION",
    "SUPPORTED_PLATFORMS",
    "WRAPPER_EXTENSION",
];

/// Where Xcode keeps a kept tree's build descriptions; the file naming the description each build used, one signature
/// a line; and llbuild's database. At the start of every build Xcode appends the description's signature to the file
/// unless it is already the last line (swift-build `BuildOperation.recordBuildUsingDescription`), so a null build, or
/// one whose request did not change, appends nothing and leaves the file as it was; and llbuild writes `build.db` on
/// every build, a null, failed or interrupted one too.
const DESCRIPTIONS: &str = "Build/Intermediates.noindex/XCBuildData";
const PRIOR: &str = "prior-build-descriptions.txt";
const BUILD_DB: &str = "build.db";
/// The most of the signatures file read, from its end: its last line is all `find` asks, 33 bytes.
const PRIOR_TAIL: u64 = 4096;
/// The bare React Native app's manifest is 41 MB.
const MANIFEST_MAX: u64 = 512 << 20;

/// The one `.app` this build made in the products folder of `configuration`; none, several, or one that is not this build's is no
/// product to pack. `started` is when the runner was called. The refusals name apps and the configuration, never this
/// Mac's paths.
pub(super) fn find(
    derived_data: &Path,
    configuration: &str,
    started: SystemTime,
) -> Result<PathBuf, String> {
    let dir = derived_data
        .join("Build/Products")
        .join(format!("{configuration}-iphonesimulator"));
    let mut apps: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| {
            format!(
                "the build left no app in Xcode's folder for {configuration} Simulator apps ({})",
                e.kind()
            )
        })?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "app") && p.is_dir())
        .collect();
    // Another scheme's app of an earlier build lies in the same folder.
    if apps.len() > 1 {
        apps.retain(|app| described(derived_data, app, started) != Ok(false));
    }
    let app = match (apps.pop(), apps.is_empty()) {
        (Some(app), true) => app,
        (None, _) => {
            return Err(format!(
                "the build left no app in Xcode's folder for {configuration} Simulator apps"
            ))
        }
        (Some(last), false) => {
            apps.push(last);
            return Err(several(derived_data, &apps, started));
        }
    };
    match described(derived_data, &app, started) {
        Ok(true) => Ok(app),
        Ok(false) => Err(format!(
            "{} in Xcode's folder for {configuration} Simulator apps was not made by this build",
            name(&app)
        )),
        Err(_) if touched_since(&app, started) => Ok(app),
        Err(why) => Err(format!(
            "{} was not made by this build, and its build description could not be read ({why})",
            name(&app)
        )),
    }
}

fn name(app: &Path) -> String {
    let name = app.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Why none of `apps`, two or more, is the product.
fn several(derived_data: &Path, apps: &[PathBuf], started: SystemTime) -> String {
    let mut names: Vec<String> = apps.iter().map(|app| name(app)).collect();
    names.sort();
    let last = names.pop().unwrap_or_default();
    let (count, names) = (apps.len(), names.join(", "));
    match described(derived_data, &apps[0], started) {
        Ok(_) => format!(
            "this scheme builds {count} apps, {names} and {last}; pass a scheme that builds one"
        ),
        Err(why) => format!(
            "there are {count} apps, {names} and {last}, and which of them this build made could not be read ({why})"
        ),
    }
}

/// Whether the build description this build used makes an app at `app`: a build ran in the kept tree since `started`
/// (its `build.db` written), so the last signature in `prior-build-descriptions.txt` is its description's, appended
/// now or by an earlier build of the same request, and that `<signature>.xcbuilddata/manifest.json`, which lists every
/// output of the build, holds the app's `"<Touch <path>>"`. `Err`: no description of this build. A build that ran in
/// another tree (`install`'s `ArchiveIntermediates`, a custom build location) leaves this tree's `build.db` alone, and
/// the line an earlier build left is not its own.
fn described(derived_data: &Path, app: &Path, started: SystemTime) -> Result<bool, String> {
    let data = derived_data.join(DESCRIPTIONS);
    if !fs::metadata(data.join(BUILD_DB)).is_ok_and(|m| changed(&m) >= started) {
        return Err(format!(
            "no build ran in this kept tree ({BUILD_DB} was not written by this build)"
        ));
    }
    let prior = tail(&data.join(PRIOR), PRIOR_TAIL)?;
    let last = String::from_utf8_lossy(&prior)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_default();
    // A file name of ours from bytes of the tree: a signature only (32 hex digits), never a path.
    if last.len() != 32 || !last.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{PRIOR} names no build description"));
    }
    let manifest = bounded(
        &data.join(format!("{last}.xcbuilddata/manifest.json")),
        MANIFEST_MAX,
    )?;
    let manifest =
        std::str::from_utf8(&manifest).map_err(|_| "its manifest is not UTF-8".to_string())?;
    let path = app.to_str().ok_or("the app's path is not UTF-8")?;
    let standard =
        crate::build::tree::unprivate(path.as_bytes()).and_then(|b| std::str::from_utf8(b).ok());
    Ok([Some(path), standard].into_iter().flatten().any(|path| {
        let output = serde_json::Value::String(format!("<Touch {path}>")).to_string();
        manifest.contains(&output)
    }))
}

/// At most the last `max` bytes of the file at `path`.
fn tail(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let read = |path: &Path| -> io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(max)))?;
        let mut bytes = Vec::new();
        file.take(max).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    read(path).map_err(|e| format!("{name}: {e}"))
}

/// The whole file at `path`, refused past `max` bytes.
fn bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let read = |path: &Path| -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    match read(path) {
        Ok(bytes) if bytes.len() as u64 > max => Err(format!("{name} is over {max} bytes")),
        Ok(bytes) => Ok(bytes),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// Whether `path` or anything under it changed at or after `since`, by the later of its modification time and its
/// inode's change time, which a copy that keeps the first still moves. What cannot be read counts as unchanged.
fn touched_since(path: &Path, since: SystemTime) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.modified().is_ok_and(|m| m >= since) || changed(&meta) >= since {
        return true;
    }
    meta.is_dir()
        && fs::read_dir(path).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| touched_since(&entry.path(), since))
        })
}

/// The later of a file's modification time and its inode's change time, which a write moves either way.
fn changed(meta: &fs::Metadata) -> SystemTime {
    let ctime =
        UNIX_EPOCH + Duration::new(meta.ctime().max(0) as u64, meta.ctime_nsec().max(0) as u32);
    meta.modified().map_or(ctime, |m| m.max(ctime))
}

#[cfg(test)]
mod tests;
