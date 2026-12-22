//! The app key: which app a build is, the one segment its namespace, and kept trees are named by; and
//! the lane's name, the segment its folders are named by.

use sha2::{Digest, Sha256};
use std::path::Path;

/// The app key: the caller's `app`, else the `sha256` in hex of the checkout's remote URL normalised
/// (`normalised_remote`), else of the project or workspace file's name, lowercased. The hash is one safe path segment
/// whatever the name holds, and no user or token in the URL reaches a folder name. A key that changes costs a cold start, never a
/// wrong build.
pub(crate) fn app_key(app: Option<&str>, remote: Option<&str>, container: &Path) -> String {
    if let Some(app) = app {
        return app.to_string();
    }
    let name = remote.and_then(normalised_remote).unwrap_or_else(|| {
        container
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_lowercase())
    });
    format!("{:x}", Sha256::digest(name))
}

/// Why `app` cannot name a namespace, if it cannot (`store::namespace::app_ok`): checked where an app enters, so
/// `prepare` runs the build of a key that is no safe path segment uncached.
pub(crate) fn check_app(app: &str) -> Result<(), String> {
    if crate::store::namespace::app_ok(app) {
        Ok(())
    } else {
        Err(format!(
            "app key {app:?} refused: an app key is one segment of A-Z a-z 0-9 . _ -, 1 to 128 characters, not . or \
             .. and not starting with _"
        ))
    }
}

/// One repository's remote as `host/path`, lowercase, whichever way git spells it: `scheme://[user[:token]@]host[:port]
/// /path`, the scp-like `[user@]host:path` (`scp_like`), or a local path (`host` empty); an IPv6 host without its
/// brackets; the user, token and port go, and so do a trailing `.git` and slashes. None for a remote with no path.
fn normalised_remote(remote: &str) -> Option<String> {
    let r = remote.trim();
    let (scheme, (authority, path)) = match r.split_once("://") {
        Some((scheme, rest)) => (scheme, rest.split_at(rest.find('/').unwrap_or(rest.len()))),
        None => ("", scp_like(r).unwrap_or(("", r))),
    };
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    // An IPv6 literal is bracketed, its port after the bracket; any other host's port follows its first colon.
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split_once(']').map_or(v6, |(h, _)| h),
        None => host.split_once(':').map_or(host, |(h, _)| h),
    };
    // git reads `file://localhost/p` as the local path `/p`, as it reads `file:///p`.
    let local = scheme.eq_ignore_ascii_case("file") && host.eq_ignore_ascii_case("localhost");
    let host = if local { "" } else { host };
    let path = path.trim_matches('/');
    let path = path
        .strip_suffix(".git")
        .unwrap_or(path)
        .trim_end_matches('/');
    (!path.is_empty()).then(|| format!("{host}/{path}").to_lowercase())
}

/// The `[user@]host` and the path of git's scp-like remote, split at the colon that ends the host, after a bracketed
/// IPv6 literal; None when a slash comes before that colon, which makes it a local path, as git reads it. A `[` with no
/// `]` is read as a local path too, where git would read a host: malformed either way, and a wrong key costs a cold
/// start, never a wrong build.
fn scp_like(r: &str) -> Option<(&str, &str)> {
    let from = match r.find('[') {
        Some(b) if !r[..b].contains([':', '/']) => b + r[b..].find(']')?,
        _ => 0,
    };
    let colon = from + r[from..].find(':')?;
    let (host, path) = (&r[..colon], &r[colon + 1..]);
    (!host.contains('/')).then_some((host, path))
}

/// Why `lane` cannot name a lane's folders, if it cannot: checked where the lane enters (`--lane`, else `$USER`),
/// before any path is built from it, since `derived/`, `plugin/` and `modules/` each join it as one segment and it
/// reaches xcodebuild's settings, where `$(` expands.
pub(crate) fn check_lane(lane: &str) -> Result<(), String> {
    one_segment("lane", lane)
}

/// Why `xcode_build` cannot name an Xcode build's folders, if it cannot: checked where it enters (`xcodebuild -version`'s
/// `Build version`, `--xcode-build`), since `store/`, the kept tree, the plugin store and the module cache each join it
/// as one segment, and an empty one or `..` would point a deletion at another lane's or Xcode's folders.
pub(crate) fn check_xcode_build(xcode_build: &str) -> Result<(), String> {
    one_segment("Xcode build", xcode_build)
}

/// `name` as one plain path segment: A-Z a-z 0-9 . _ -, 1 to 128 characters, not `.` or `..`, not starting with `-`.
fn one_segment(what: &str, name: &str) -> Result<(), String> {
    let plain = (1..=128).contains(&name.len())
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if plain {
        Ok(())
    } else {
        Err(format!(
            "{what} {name:?} refused: it names a folder, so it is one segment of A-Z a-z 0-9 . _ -, 1 to 128 \
             characters, not . or .. and not starting with -"
        ))
    }
}

#[cfg(test)]
mod tests;
