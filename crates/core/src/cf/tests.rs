//! Parity tests comparing macOS CoreFoundation readers against `/usr/bin/plutil` and `/usr/bin/defaults`.

#![cfg(target_os = "macos")]

use super::mac_cf::{preference, CfRef, Plist};
use super::{read_plist_key, Pref};
use crate::apppack::checks::{ABSENT, PLUTIL};
use crate::buildcache::DEFAULTS_BIN;
use crate::tests::scratch;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const ALL_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.draftvm.Shopper</string>
<key>OverridingXCConfigPath</key><string>/x/ov.xcconfig</string>
<key>Empty</key><string></string>
<key>Space</key><string> </string>
<key>Newline</key><string>
</string>
<key>Unicode</key><string>Ångström-λ</string>
<key>Built</key><date>2026-11-13T00:00:00Z</date>
<key>Family</key><array><integer>1</integer></array>
<key>Count</key><integer>42</integer>
<key>Ratio</key><real>3.5</real>
<key>Raw</key><data>AQID</data>
<key>Flag</key><true/>
<key>Sub</key><dict><key>a</key><string>b</string></dict>
</dict></plist>
"#;

struct Unlock(PathBuf, u32);

impl Drop for Unlock {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

fn tool_plutil(info: &Path, key: &str) -> Result<String, String> {
    let mut cmd = Command::new(PLUTIL);
    cmd.args(["-extract", key, "raw", "-expect", "string", "-o", "-"])
        .arg(info);
    let out = crate::one_spawn::output(&mut cmd).map_err(|e| e.to_string())?;
    if out.status.success() {
        let v = String::from_utf8_lossy(&out.stdout);
        Ok(v.strip_suffix('\n').unwrap_or(&v).to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn plutil_lint(info: &Path) -> io::Result<bool> {
    Ok(crate::one_spawn::status(Command::new(PLUTIL).arg("-lint").arg(info))?.success())
}

fn tool_defaults_path(path_no_ext: &Path, key: &str) -> io::Result<Result<String, String>> {
    let out = crate::one_spawn::output(
        Command::new(DEFAULTS_BIN)
            .arg("read")
            .arg(path_no_ext)
            .arg(key),
    )?;
    if out.status.success() {
        let v = String::from_utf8_lossy(&out.stdout);
        Ok(Ok(v.strip_suffix('\n').unwrap_or(&v).to_string()))
    } else {
        Ok(Err(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

#[test]
fn plist_matches_real_plutil_and_defaults_across_formats_and_types() {
    let dir = scratch("cf-plist-types");
    let xml = dir.join("Info.plist");
    fs::write(&xml, ALL_TYPES_XML).unwrap();
    let bin = dir.join("Binary.plist");
    fs::copy(&xml, &bin).unwrap();
    assert!(
        crate::one_spawn::status(Command::new(PLUTIL).args(["-convert", "binary1"]).arg(&bin))
            .unwrap()
            .success()
    );
    assert!(fs::read(&bin).unwrap().starts_with(b"bplist00"));

    let strings = [
        "CFBundleIdentifier",
        "OverridingXCConfigPath",
        "Empty",
        "Space",
        "Newline",
        "Unicode",
    ];
    let non_strings = ["Built", "Family", "Count", "Ratio", "Raw", "Flag", "Sub"];
    for file in [&xml, &bin] {
        assert!(plutil_lint(file).unwrap());
        let parsed = Plist::from_file(file).unwrap();
        assert!(parsed.is_dict());
        let no_ext = file.with_extension("");
        for key in strings {
            let cf_res = read_plist_key(Path::new(PLUTIL), file, key).unwrap();
            let tool_res = tool_plutil(file, key).unwrap();
            assert_eq!(cf_res.unwrap(), tool_res, "{}: {key}", file.display());
            if key == "Unicode" {
                // `/usr/bin/defaults` escapes non-ASCII with NonLossyASCII (`\305...\u03bb`); CF returns raw UTF-8 like plutil.
                assert_eq!(parsed.get(key), Some(Pref::String("Ångström-λ".into())));
                assert!(tool_defaults_path(&no_ext, key).unwrap().is_ok());
            } else {
                assert_eq!(
                    parsed.get(key),
                    Some(Pref::String(
                        tool_defaults_path(&no_ext, key).unwrap().unwrap()
                    )),
                    "defaults parity {}: {key}",
                    file.display()
                );
            }
        }
        for key in non_strings {
            let cf_err = read_plist_key(Path::new(PLUTIL), file, key)
                .unwrap()
                .unwrap_err();
            assert_eq!(cf_err.kind(), io::ErrorKind::InvalidData);
            assert!(!cf_err.to_string().contains(ABSENT), "{cf_err}");
            assert!(tool_plutil(file, key).is_err());
            assert_eq!(parsed.get(key), Some(Pref::NonString));
            assert!(tool_defaults_path(&no_ext, key).unwrap().is_ok());
        }
        let absent_err = read_plist_key(Path::new(PLUTIL), file, "NoSuchKey")
            .unwrap()
            .unwrap_err();
        assert_eq!(absent_err.kind(), io::ErrorKind::InvalidData);
        assert!(absent_err.to_string().contains(ABSENT), "{absent_err}");
        assert!(tool_plutil(file, "NoSuchKey").unwrap_err().contains(ABSENT));
        assert_eq!(parsed.get("NoSuchKey"), Some(Pref::Missing));
        assert!(tool_defaults_path(&no_ext, "NoSuchKey").unwrap().is_err());
    }
}

#[test]
fn plist_matches_real_plutil_and_defaults_on_non_dict_and_error_files() {
    let dir = scratch("cf-plist-errors");
    let arr = dir.join("Array.plist");
    fs::write(
        &arr,
        "<?xml version=\"1.0\"?><plist version=\"1.0\"><array><string>x</string></array></plist>",
    )
    .unwrap();
    assert!(plutil_lint(&arr).unwrap());
    let arr_parsed = Plist::from_file(&arr).unwrap();
    assert!(!arr_parsed.is_dict());
    assert_eq!(
        arr_parsed.get("OverridingXCConfigPath"),
        Some(Pref::Missing)
    );
    assert!(
        tool_defaults_path(&arr.with_extension(""), "OverridingXCConfigPath")
            .unwrap()
            .is_err()
    );
    assert!(
        read_plist_key(Path::new(PLUTIL), &arr, "CFBundleIdentifier")
            .unwrap()
            .is_err()
    );

    let corrupt = dir.join("Corrupt.plist");
    fs::write(&corrupt, b"not a valid plist {{{").unwrap();
    assert!(!plutil_lint(&corrupt).unwrap());
    assert_eq!(
        Plist::from_file(&corrupt).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );

    let missing = dir.join("Missing.plist");
    assert_eq!(
        Plist::from_file(&missing).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );

    let unreadable = dir.join("Unreadable.plist");
    fs::write(&unreadable, ALL_TYPES_XML).unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    let _u1 = Unlock(unreadable.clone(), 0o644);
    if fs::read(&unreadable).is_err() {
        assert!(!plutil_lint(&unreadable).unwrap());
        assert_eq!(
            Plist::from_file(&unreadable).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    let locked = dir.join("locked");
    fs::create_dir_all(&locked).unwrap();
    let inside = locked.join("in.plist");
    fs::write(&inside, ALL_TYPES_XML).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let _u2 = Unlock(locked, 0o755);
    if fs::read(&inside).is_err() {
        assert!(!plutil_lint(&inside).unwrap());
        assert_eq!(
            Plist::from_file(&inside).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}

struct CleanDomain {
    domain: String,
    current_host: bool,
}

impl CleanDomain {
    fn new(current_host: bool) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        Self {
            domain: format!("dev.draftvm.cf-parity.{}.{n}", std::process::id()),
            current_host,
        }
    }

    fn defaults(&self, args: &[&str]) -> io::Result<std::process::Output> {
        let mut cmd = Command::new(DEFAULTS_BIN);
        if self.current_host {
            cmd.arg("-currentHost");
        }
        cmd.args(args);
        crate::one_spawn::output(&mut cmd)
    }
}

impl Drop for CleanDomain {
    fn drop(&mut self) {
        let mut cmd = Command::new(DEFAULTS_BIN);
        if self.current_host {
            cmd.arg("-currentHost");
        }
        cmd.args(["delete", &self.domain]);
        let _ = crate::one_spawn::output(&mut cmd);
    }
}

#[test]
fn preference_sees_defaults_write_and_delete_immediately_in_both_host_scopes() {
    const KEY: &str = "OverridingXCConfigPath";
    for current_host in [false, true] {
        let dom = CleanDomain::new(current_host);
        assert_eq!(
            preference(Some(&dom.domain), current_host, KEY),
            Some(Pref::Missing),
            "before write (current_host={current_host})"
        );
        for val in ["/x/ov.xcconfig", "", " ", "\n", " /x/with space.xcconfig"] {
            let w = dom
                .defaults(&["write", &dom.domain, KEY, "-string", val])
                .unwrap();
            assert!(
                w.status.success(),
                "defaults write {val:?}: {}",
                String::from_utf8_lossy(&w.stderr)
            );
            let r = dom.defaults(&["read", &dom.domain, KEY]).unwrap();
            assert!(r.status.success());
            let tool_val = String::from_utf8_lossy(&r.stdout);
            let tool_val = tool_val.strip_suffix('\n').unwrap_or(&tool_val);
            assert_eq!(tool_val, val);
            assert_eq!(
                preference(Some(&dom.domain), current_host, KEY),
                Some(Pref::String(val.to_string())),
                "after write {val:?} (current_host={current_host})"
            );
            assert_eq!(
                preference(Some(&dom.domain), !current_host, KEY),
                Some(Pref::Missing),
                "opposite host scope saw {val:?}"
            );
        }
        for args in [
            &["write", dom.domain.as_str(), KEY, "-int", "42"][..],
            &["write", dom.domain.as_str(), KEY, "-bool", "YES"][..],
            &["write", dom.domain.as_str(), KEY, "-array", "a", "b"][..],
        ] {
            assert!(dom.defaults(args).unwrap().status.success());
            assert_eq!(
                preference(Some(&dom.domain), current_host, KEY),
                Some(Pref::NonString),
                "non-string {args:?} (current_host={current_host})"
            );
        }
        assert!(dom
            .defaults(&["delete", &dom.domain, KEY])
            .unwrap()
            .status
            .success());
        assert_eq!(
            preference(Some(&dom.domain), current_host, KEY),
            Some(Pref::Missing),
            "after delete (current_host={current_host})"
        );
    }
    for current_host in [false, true] {
        let mut cmd = Command::new(DEFAULTS_BIN);
        if current_host {
            cmd.arg("-currentHost");
        }
        let absent =
            crate::one_spawn::output(cmd.args(["read", "-g", "DevDraftvmAbsentProbeKey"])).unwrap();
        assert!(!absent.status.success());
        assert_eq!(
            preference(None, current_host, "DevDraftvmAbsentProbeKey"),
            Some(Pref::Missing)
        );
    }
    let locale =
        crate::one_spawn::output(Command::new(DEFAULTS_BIN).args(["read", "-g", "AppleLocale"]))
            .unwrap();
    if locale.status.success() {
        let v = String::from_utf8_lossy(&locale.stdout);
        let v = v.strip_suffix('\n').unwrap_or(&v);
        assert_eq!(
            preference(None, false, "AppleLocale"),
            Some(Pref::String(v.to_string()))
        );
    } else {
        assert_eq!(preference(None, false, "AppleLocale"), Some(Pref::Missing));
    }
}

/// A null from CoreFoundation (the error after a parse that worked, a key with no value) is `None` and never released:
/// `then_some(Self(raw))` would build the wrapper first and drop it on a null, calling `CFRelease(NULL)`.
#[test]
fn a_null_from_core_foundation_is_none_and_never_released() {
    // SAFETY: a null is one of `CfRef::new`'s two allowed inputs.
    assert!(unsafe { CfRef::new(std::ptr::null()) }.is_none());
}
