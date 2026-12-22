//! The app key: the caller's, else the sha256 of the normalised remote, else of the project file's name. Every
//! expected digest comes from Python's hashlib, not from the code under test.

use super::*;
use crate::buildcache::tests::REPO;
use std::path::Path;

/// sha256("github.com/draftvm/other"), sha256("/srv/repos/sample"), sha256("sample.xcodeproj") and
/// sha256("my app.xcworkspace"), from Python's hashlib.
const OTHER: &str = "8d20789e2a6c39aaf5ddfec57442359ba09bdfc82633b817f491609ecd565ed5";
const LOCAL: &str = "738f5868b9cf9a7775d6db38355370fa83ba0174a450a1367ddd587a87e8d19b";
const PROJECT: &str = "88c5762cf88cc152ee3b0c3e6b26d2ca12b7db0fe5e5ba32ca9e6a82e61520cc";
/// sha256("::1/o/x"), sha256("::2/o/x") and sha256("/srv/repos/a:b/sample"), from Python's hashlib.
const V6: &str = "6431fb3eb84ed12a42b46da32f2bde7dd82d0c303948e1d1770f92ba1824a888";
const V6_OTHER: &str = "e7a06fcdb7ff7faca1bb2cd59b1e5a56515a52e410a72a27d0a20c0e7a9f6461";
const COLON: &str = "11d9a9bab94344736ff93f4dfd32d36f26fcfd913773b365486bd9163d8dc892";
/// sha256("host.example/team/[x]"), from Python's hashlib.
const BRACKET: &str = "ce322322eef16351db46ad5d4f440bd37d0ee955696c58227b8ae38bc98f4e16";
const SPACED: &str = "7d8f3a0e42dcf153077b5a8b4f378b3f7606a67a1b85f630b86541259ebcbb5a";

/// Every spelling git accepts for one repository gives one key: https, ssh and scp-like, any user or token, any port,
/// `.git` and trailing slashes, the host's and the path's case. Either hash is one path segment
/// take, whatever the name holds.
#[test]
fn the_app_key_is_the_callers_else_the_hashed_remote_else_the_project_file() {
    let p = Path::new("/w/Sample/Sample.xcodeproj");
    assert_eq!(app_key(Some("shop"), Some("https://x/y.git"), p), "shop");
    for remote in [
        "https://github.com/draftvm/sample",
        "https://GitHub.com/DraftVM/Sample.git/",
        "https://github.com/draftvm/sample//",
        "http://github.com/draftvm/sample",
        "git@github.com:DraftVM/Sample.git",
        "git@github.com:/draftvm/sample",
        "ssh://git@github.com/draftvm/sample.git",
        "ssh://git@github.com:22/draftvm/sample",
        "git+ssh://github.com/draftvm/sample",
        "git://github.com/draftvm/sample.git",
        "https://x-access-token:ghs_S3CRET@github.com/draftvm/sample.git",
        "https://ghp_S3CRET@github.com:443/draftvm/sample",
        "  https://github.com/draftvm/sample\n",
    ] {
        assert_eq!(app_key(None, Some(remote), p), REPO, "{remote:?}");
    }
    assert_eq!(
        app_key(None, Some("git@github.com:draftvm/other.git"), p),
        OTHER
    );
    assert_eq!(app_key(None, Some("/srv/repos/sample.git"), p), LOCAL);
    // An IPv6 host is bracketed, its port after the bracket: every spelling of one host and path is one key.
    for remote in [
        "ssh://git@[::1]:22/o/x",
        "ssh://git@[::1]/o/x.git",
        "https://[::1]/o/x",
        "https://tok@[::1]:8443/o/x/",
        "git@[::1]:o/x.git",
    ] {
        assert_eq!(app_key(None, Some(remote), p), V6, "{remote:?}");
    }
    assert_eq!(app_key(None, Some("https://[::2]/o/x"), p), V6_OTHER);
    // A bracket after the host's colon is the path's, never an IPv6 host's.
    assert_eq!(
        app_key(None, Some("git@host.example:team/[x].git"), p),
        BRACKET
    );
    // A colon after a slash is a local path's, never an scp-like host's end, as git reads it.
    assert_eq!(app_key(None, Some("/srv/repos/a:b/sample.git"), p), COLON);
    assert_eq!(app_key(None, Some("file:///srv/repos/sample/"), p), LOCAL);
    // git reads `file://localhost/p` as the local path `/p`, as it reads `file:///p`.
    assert_eq!(
        app_key(None, Some("file://localhost/srv/repos/sample.git"), p),
        LOCAL
    );
    for host in [
        "https://localhost/srv/repos/sample",
        "file://elsewhere/srv/repos/sample",
    ] {
        assert_ne!(
            app_key(None, Some(host), p),
            LOCAL,
            "{host}: a host of its own"
        );
    }
    // One path segment, which no token or user survives into.
    assert_eq!(
        crate::store::namespace::ns_dir(REPO, "d1"),
        Some(format!("{REPO}/d1"))
    );
    for (remote, none) in [
        (None, "nothing"),
        (Some(""), "empty"),
        (Some(" \n"), "blank"),
        (Some("https://github.com"), "no path"),
        (Some("git@github.com:"), "no path"),
    ] {
        assert_eq!(app_key(None, remote, p), PROJECT, "{none}");
    }
    let spaced = Path::new("/w/My App/My App.xcworkspace");
    assert_eq!(app_key(None, None, spaced), SPACED);
    assert!(crate::store::namespace::ns_dir(SPACED, "d1").is_some());
}

/// A lane and an Xcode build each join the cache root's folders as one segment and reach xcodebuild's settings: a name
/// that would climb out of the cache root, point a deletion at another lane's or Xcode's folders, split an argument,
/// expand as a macro or read as an option is refused.
#[test]
fn a_lane_and_an_xcode_build_are_each_one_plain_segment() {
    for ok in [
        "dv-p01",
        "jane.doe",
        "_lab",
        "a",
        "27B52",
        "l".repeat(128).as_str(),
    ] {
        assert_eq!(check_lane(ok), Ok(()), "{ok}");
        assert_eq!(check_xcode_build(ok), Ok(()), "{ok}");
    }
    for bad in [
        "",
        ".",
        "..",
        "../x",
        "a/b",
        "/abs",
        "a b",
        "a\tb",
        "$(HOME)",
        "$USER",
        "-p",
        "é",
        "l".repeat(129).as_str(),
    ] {
        let why = check_lane(bad).unwrap_err();
        assert!(why.starts_with(&format!("lane {bad:?} refused: ")), "{why}");
        let why = check_xcode_build(bad).unwrap_err();
        assert!(
            why.starts_with(&format!("Xcode build {bad:?} refused: ")),
            "{why}"
        );
    }
}
