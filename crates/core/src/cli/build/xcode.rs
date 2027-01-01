//! Which Xcode a developer folder holds.

use crate::apppack::checks::{string_at, PLUTIL};
use crate::buildcache::check_xcode_build;
use std::error::Error;
use std::io;
use std::path::Path;
use std::process::Command;

/// The `Build version` line of `xcodebuild -version`: `27B52`.
pub(super) fn xcode_build(version: &str) -> Result<String, String> {
    let xb = version
        .lines()
        .find_map(|l| l.strip_prefix("Build version "))
        .map(|b| b.trim().to_string())
        .ok_or("xcodebuild -version printed no Build version")?;
    check_xcode_build(&xb)?;
    Ok(xb)
}

/// The Xcode build of `developer_dir`: its bundle's `ProductBuildVersion`, which `xcodebuild -version` prints as its
/// `Build version`, read from `version.plist` via `checks::string_at` (in-process CoreFoundation on macOS, `plutil`
/// elsewhere) where `xcodebuild -version` takes 73 ms of every build. `version` runs the tool, and only for a folder
/// that is no Xcode bundle's (`<x>.app` or its `Contents/Developer`), whose plist does not read, or whose value does
/// not pass `check_xcode_build`.
pub(super) fn xcode_build_of(
    developer_dir: &Path,
    plutil: &Path,
    version: impl FnOnce() -> io::Result<String>,
) -> Result<String, Box<dyn Error>> {
    let app = match developer_dir.extension() {
        Some(ext) if ext == "app" => Some(developer_dir),
        _ if developer_dir.ends_with("Contents/Developer") => developer_dir
            .parent()
            .and_then(Path::parent)
            .filter(|app| app.extension().is_some_and(|ext| ext == "app")),
        _ => None,
    };
    let plist = app.map(|app| app.join("Contents/version.plist"));
    let read = plist.and_then(|plist| {
        let xb = string_at(plutil, &plist, "ProductBuildVersion").ok()?;
        check_xcode_build(&xb).is_ok().then_some(xb)
    });
    match read {
        Some(xb) => Ok(xb),
        None => Ok(xcode_build(&version()?)?),
    }
}

/// `xcode_build_of` with this Mac's own tools.
pub(super) fn this_xcode(developer_dir: &Path) -> Result<String, Box<dyn Error>> {
    xcode_build_of(developer_dir, Path::new(PLUTIL), || {
        let version = crate::one_spawn::output(Command::new("xcodebuild").arg("-version"))?;
        Ok(String::from_utf8_lossy(&version.stdout).into_owned())
    })
}
