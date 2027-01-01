//! The `build` verb's flags and the Xcode build, read from its bundle or from `xcodebuild -version`.

use super::xcode::{xcode_build, xcode_build_of};
use super::*;

mod fill;

fn parse(all: &[String]) -> Result<Args, String> {
    super::parse(&crate::cli::PROGRAM, all)
}

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn defaults_and_the_agents_arguments_after_the_double_dash() {
    let a = parse(&argv(&[
        "--project",
        "/w/S.xcodeproj",
        "--scheme",
        "S",
        "--",
        "-quiet",
        "--json",
        "clean",
    ]))
    .unwrap();
    assert!(matches!(&a.req.container, Container::Project(p) if p == Path::new("/w/S.xcodeproj")));
    assert_eq!(
        (a.req.scheme.as_str(), a.req.configuration.as_str()),
        ("S", "Debug")
    );
    assert_eq!(a.req.destination, "generic/platform=iOS Simulator");
    assert_eq!(a.req.agent_args, argv(&["-quiet", "--json", "clean"]));
    assert_eq!(a.req.cache, CacheWanted::On);
    assert!(!a.json, "--json after -- is the agent's");
    assert_eq!(
        (a.lane, a.root, a.socket, a.req.app),
        (None, None, None, None)
    );
    assert_eq!((a.device, a.device_set, a.always), (None, None, false));
}

#[test]
fn every_flag_is_read() {
    let a = parse(&argv(&[
        "--workspace",
        "/w/S.xcworkspace",
        "--scheme",
        "S",
        "--configuration",
        "Release",
        "--destination",
        "d",
        "--lane",
        "b",
        "--app",
        "shop",
        "--cache",
        "off",
        "--root",
        "/r",
        "--socket",
        "/s",
        "--json",
        "--device",
        "2661be54-dc11-4f52-a9ab-1c0bc767a4ae",
        "--device-set",
        "/sets/a",
        "--build",
        "always",
    ]))
    .unwrap();
    assert_eq!(
        a.device.as_ref().map(Udid::as_str),
        Some("2661BE54-DC11-4F52-A9AB-1C0BC767A4AE")
    );
    assert_eq!((a.device_set, a.always), (Some("/sets/a".into()), true));
    assert!(
        matches!(&a.req.container, Container::Workspace(p) if p == Path::new("/w/S.xcworkspace"))
    );
    assert_eq!(
        (a.req.configuration.as_str(), a.req.destination.as_str()),
        ("Release", "d")
    );
    assert_eq!(
        (a.lane.as_deref(), a.req.app.as_deref()),
        (Some("b"), Some("shop"))
    );
    assert_eq!((a.root, a.socket), (Some("/r".into()), Some("/s".into())));
    assert_eq!(a.req.cache, CacheWanted::Off);
    assert!(a.json);
    assert!(a.req.agent_args.is_empty());
}

#[test]
fn refusals_carry_the_usage_line() {
    for bad in [
        &["--scheme", "S"][..],
        &["--project", "p", "--workspace", "w", "--scheme", "S"],
        &["--project", "p"],
        &["--project", "p", "--scheme", "S", "--cache", "on"],
        &["--project", "p", "--scheme", "S", "--device", "iPhone 17"],
        &["--project", "p", "--scheme", "S", "--build", "always"],
        &["--project", "p", "--scheme", "S", "--device-set", "/sets/a"],
        &[
            "--project",
            "p",
            "--scheme",
            "S",
            "--device",
            "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE",
            "--build",
            "never",
        ],
    ] {
        let e = parse(&argv(bad)).unwrap_err();
        assert!(e.contains("\nusage: draftvm-cache build"), "{bad:?}: {e}");
    }
}

/// The caller's name is the usage line's word.
#[test]
fn the_usage_line_names_the_caller() {
    let p = Program {
        name: "x",
        ..crate::cli::PROGRAM
    };
    let e = super::parse(&p, &[]).unwrap_err();
    assert!(
        e.starts_with("exactly one of --project and --workspace\nusage: x build (--project "),
        "{e}"
    );
}

#[test]
fn the_xcode_build_is_read_from_the_version_output() {
    assert_eq!(
        xcode_build("Xcode 27.2\nBuild version 27B52\n"),
        Ok("27B52".into())
    );
    assert_eq!(
        xcode_build("Xcode 27.2\n"),
        Err("xcodebuild -version printed no Build version".into())
    );
    for odd in [
        "Build version \n",
        "Build version ..\n",
        "Build version 27/B52\n",
    ] {
        assert!(
            xcode_build(odd).unwrap_err().starts_with("Xcode build "),
            "{odd:?}"
        );
    }
}

/// A folder with a fake `plutil` that answers `extract`'s arguments with `said` for a file that exists, and an Xcode
/// bundle beside it whose `version.plist` it reads.
fn bundle(name: &str, said: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("dvw-xb-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Xcode-9.app/Contents/Developer")).unwrap();
    std::fs::write(dir.join("Xcode-9.app/Contents/version.plist"), "").unwrap();
    let plutil = dir.join("plutil");
    let script = format!(
        "#!/bin/sh\n[ \"$1 $2 $3 $4 $5 $6 $7\" = '-extract ProductBuildVersion raw -expect string -o -' ] && [ -f \"$8\" ] && printf '{said}'\n"
    );
    // Written by a child `sh`, never by this process: a file it held open for writing could not run (ETXTBSY) while
    // another test thread forks.
    let write = "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"";
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", write, "sh"]).arg(&script).arg(&plutil);
    let written = crate::one_spawn::status(&mut sh).unwrap();
    assert!(written.success(), "{} was not written", plutil.display());
    (dir, plutil)
}

/// The Xcode build is the bundle's `ProductBuildVersion`, as `xcodebuild -version` prints it, read in 5 ms where the
/// tool's start is 75 ms of every build: the tool runs only when there is no bundle, or its value does not pass.
#[test]
fn the_xcode_build_is_the_bundle_s_version_and_xcodebuild_only_its_fallback() {
    let (dir, plutil) = bundle("plist", "27B52\\n");
    let never = || -> io::Result<String> { panic!("xcodebuild -version ran") };
    for developer_dir in ["Xcode-9.app/Contents/Developer", "Xcode-9.app"] {
        let got = xcode_build_of(&dir.join(developer_dir), &plutil, never);
        assert_eq!(got.unwrap(), "27B52", "{developer_dir}");
    }
    let tool = || Ok("Xcode 9\nBuild version 9A1\n".to_string());
    let elsewhere = dir.join("CommandLineTools");
    assert_eq!(xcode_build_of(&elsewhere, &plutil, tool).unwrap(), "9A1");
    // A bundle that is not an app, and an app's folder that is not its Developer: the tool, never the plist they reach.
    std::fs::create_dir_all(dir.join("Xcode-9.bundle/Contents")).unwrap();
    std::fs::write(dir.join("Xcode-9.bundle/Contents/version.plist"), "").unwrap();
    for developer_dir in ["Xcode-9.bundle", "Xcode-9.app/Contents/Resources"] {
        let got = xcode_build_of(&dir.join(developer_dir), &plutil, tool);
        assert_eq!(got.unwrap(), "9A1", "{developer_dir}");
    }
    let _ = std::fs::remove_dir_all(dir);
    let (dir, plutil) = bundle("odd", "27/B52\\n");
    let developer_dir = dir.join("Xcode-9.app/Contents/Developer");
    assert_eq!(
        xcode_build_of(&developer_dir, &plutil, tool).unwrap(),
        "9A1"
    );
    let _ = std::fs::remove_dir_all(dir);
    let (dir, plutil) = bundle("silent", "");
    let developer_dir = dir.join("Xcode-9.app/Contents/Developer");
    assert_eq!(
        xcode_build_of(&developer_dir, &plutil, tool).unwrap(),
        "9A1"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// The real `plutil` on a real bundle's plist gives what `xcodebuild -version` prints.
#[cfg(target_os = "macos")]
#[test]
fn the_real_plutil_reads_a_bundle_s_version() {
    let (dir, _) = bundle("real", "");
    let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>BuildVersion</key>
	<string>2</string>
	<key>ProductBuildVersion</key>
	<string>27B52</string>
</dict>
</plist>
"#;
    std::fs::write(dir.join("Xcode-9.app/Contents/version.plist"), plist).unwrap();
    let never = || -> io::Result<String> { panic!("xcodebuild -version ran") };
    let developer_dir = dir.join("Xcode-9.app/Contents/Developer");
    let got = xcode_build_of(&developer_dir, Path::new(PLUTIL), never);
    assert_eq!(got.unwrap(), "27B52");
    let _ = std::fs::remove_dir_all(dir);
}

/// A miss waits for another build of its key 10 min, a third of its kept tree's wait: long enough for a fresh lane's
/// build of the bare React Native sample twice (153 to 265 s, the proofs of 2026-11-15, where 120 s cut each waiter
/// short), and short enough that a build of the same tree behind the waiter, which holds its tree the whole wait,
/// still gets it within the tree's 30 min.
#[test]
fn a_miss_waits_for_another_build_of_its_key_well_under_its_kept_trees_wait() {
    let w = wanted(None, false);
    assert_eq!(
        (w.join, w.tree_wait),
        (
            std::time::Duration::from_secs(600),
            std::time::Duration::from_secs(1800)
        )
    );
}

/// With no fake named, a build runs CoreSimulator's `simctl` and the system's `defaults`, written out, never `PATH`'s.
#[test]
fn a_build_runs_the_systems_simctl_and_defaults() {
    let simctl = "/Library/Developer/PrivateFrameworks/CoreSimulator.framework/Versions/A/Resources/bin/simctl";
    assert_eq!(simctl_bin(), PathBuf::from(simctl));
    assert_eq!(defaults_bin(), PathBuf::from("/usr/bin/defaults"));
}
