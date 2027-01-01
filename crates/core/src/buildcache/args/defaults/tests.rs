//! The default's reads against fakes: `defaults`' answers, the lane's user, every route and its delete, the bound, and
//! the reads running at once.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

mod plists;
mod resolve;

/// The bound the tests give reads that should answer: generous, so a loaded host never fails them (rule 16).
const ANSWERS: Duration = Duration::from_secs(30);

/// `defaults read`'s answers. A value is printed with one newline after it, so an empty one, which xcodebuild reads
/// as unset, is a lone newline; one of whitespace alone, `" \n"` or `"\n\n"`, names a file xcodebuild reads, and is a
/// value, untrimmed, as is anything else printed.
#[test]
fn the_default_is_its_value_none_when_absent_and_an_error_otherwise() {
    let gone = b"2026-11-09 14:15:15.779 defaults[59518:52177594] \nThe domain/default pair of (com.apple.dt.xcodebuild, OverridingXCConfigPath) does not exist\n";
    let no_key = b"Error: Could not find key 'OverridingXCConfigPath' in domain 'com.apple.dt.xcodebuild'.\n";
    let no_domain = b"Error: Domain 'com.apple.dt.xcodebuild' not found.\n";
    assert_eq!(
        default_from(true, b"/x/ov.xcconfig\n", b""),
        Ok(Some("/x/ov.xcconfig".into()))
    );
    assert_eq!(default_from(false, b"", gone), Ok(None));
    assert_eq!(default_from(false, b"", no_key), Ok(None));
    assert_eq!(default_from(false, b"", no_domain), Ok(None));
    let half = default_from(
        false,
        b"",
        b"Error: Domain 'com.apple.dt.xcodebuild' is busy.\n",
    );
    assert!(half.is_err(), "{half:?}");
    assert_eq!(default_from(true, b"\n", b""), Ok(None));
    for (out, value) in [
        (&b" \n"[..], " "),
        (b"\n\n", "\n"),
        (b" /x/ov.xcconfig\n", " /x/ov.xcconfig"),
        (b"", ""),
    ] {
        assert_eq!(
            default_from(true, out, b""),
            Ok(Some(value.into())),
            "{out:?}"
        );
    }
    let e = default_from(false, b"", b"cfprefsd: connection invalid\n").unwrap_err();
    assert_eq!(e, "cfprefsd: connection invalid");
}

/// The reads' spawn: a host with no `defaults` at all has no default anywhere; a program that answers is read as
/// `defaults` is, and one that fails is an error.
#[test]
fn a_host_without_defaults_has_no_default_and_a_reply_is_read() {
    let app = routes("u")[..1].to_vec();
    let read = |p: &str| read_all(Path::new(p), Path::new(PLUTIL), &app, ANSWERS);
    assert_eq!(read("/nonexistent/defaults").ok(), Some(vec![None]));
    let asked = format!("read {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}");
    assert_eq!(read("/bin/echo").ok(), Some(vec![Some(asked)]));
    assert!(read("/usr/bin/false").is_err(), "a failed read");
    assert!(
        read("/etc/hosts").is_err(),
        "a spawn that fails but not for a missing program"
    );
}

#[test]
fn the_default_is_read_only_as_the_lanes_user() {
    let me = this_uid();
    let asked = format!("read {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}");
    let read = lane_default(Path::new("/bin/echo"), me, ANSWERS)
        .ok()
        .flatten();
    assert_eq!(read.map(|d| d.path).as_deref(), Some(asked.as_str()));
    let e = lane_default(Path::new("/bin/echo"), me ^ 1, ANSWERS)
        .unwrap_err()
        .to_string();
    assert!(e.contains(&format!("(uid {})", me ^ 1)), "{e}");
    assert!(e.contains(&format!("(uid {me})")), "{e}");
}

/// The build's read runs the `defaults` its caller names, never one of its own, so the binary's test reaches it with
/// a fake: `/bin/echo`, which answers every read, is the default of the first place, with its delete.
#[test]
fn the_builds_read_runs_the_defaults_its_caller_names() {
    let read = overriding_default(Path::new("/bin/echo"), this_uid()).unwrap();
    let want = StoredDefault {
        path: format!("read {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}"),
        delete: format!("defaults delete {XCODEBUILD_DOMAIN} {OVERRIDING_DEFAULT}"),
    };
    assert_eq!(read, Some(want));
}

/// The user name of a uid, from the user database, as `id -un` gives it; a uid with no entry has none.
#[test]
fn a_uid_has_its_login_name_and_one_without_an_entry_none() {
    let id = crate::one_spawn::output(Command::new("id").arg("-un")).unwrap();
    let want = String::from_utf8_lossy(&id.stdout).trim().to_string();
    assert_eq!(user_name(this_uid()), Some(want));
    assert_eq!(user_name(3_999_999_999), None);
}

/// A fake `defaults` in a scratch folder of its own, removed when it is dropped.
struct FakeDefaults(PathBuf);

impl FakeDefaults {
    /// One that records each call beside it, runs `answer` for a read with `args` and says the key does not exist to
    /// every other, as macOS 26 does.
    fn new(name: &str, args: &str, answer: &str) -> FakeDefaults {
        FakeDefaults::with(
            name,
            &format!(
                "echo \"$*\" >> \"$0.calls\"\nif [ \"$*\" = \"{args}\" ]; then {answer}; fi\n\
                 echo 'The domain/default pair of (x, OverridingXCConfigPath) does not exist' >&2\nexit 1\n"
            ),
        )
    }

    fn with(name: &str, body: &str) -> FakeDefaults {
        let fake = FakeDefaults(crate::tests::scratch(&format!("defaults-{name}")));
        fake.tool("defaults", body);
        fake
    }

    /// Another program beside it, `name`, a shell script of `body`: the lint, or `defaults` itself.
    fn tool(&self, name: &str, body: &str) -> PathBuf {
        let path = self.0.join(name);
        crate::tests::script(&path, &format!("#!/bin/sh\n{body}"));
        path
    }

    fn program(&self) -> PathBuf {
        self.0.join("defaults")
    }

    /// The calls a program of this folder recorded in `<name>.calls`, sorted.
    fn calls_of(&self, name: &str) -> Vec<String> {
        let all = std::fs::read_to_string(self.0.join(format!("{name}.calls"))).unwrap_or_default();
        let mut calls: Vec<String> = all.lines().map(String::from).collect();
        calls.sort();
        calls
    }
}

impl Drop for FakeDefaults {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `/Library/Preferences`, the machine's Managed Preferences and the user's; each with the command that deletes it
/// there. Through a fake `defaults`, every route read on this host, a domain always and a place when its plist exists
/// (`read_all`), is asked; a value in any is the build's refusal with that command, and a read that fails names its
/// route.
#[test]
fn every_place_xcodebuild_reads_the_default_from_is_read() {
    let me = this_uid();
    let id = crate::one_spawn::output(Command::new("id").arg("-un")).unwrap();
    let user = String::from_utf8_lossy(&id.stdout).trim().to_string();
    let managed = format!("/Library/Managed Preferences/{user}");
    let routes = [
        (
            "read com.apple.dt.xcodebuild OverridingXCConfigPath".to_string(),
            "defaults delete com.apple.dt.xcodebuild OverridingXCConfigPath".to_string(),
        ),
        (
            "-currentHost read com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
            "defaults -currentHost delete com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
        ),
        (
            "read com.apple.dt.Xcode OverridingXCConfigPath".into(),
            "defaults delete com.apple.dt.Xcode OverridingXCConfigPath".into(),
        ),
        (
            "-currentHost read com.apple.dt.Xcode OverridingXCConfigPath".into(),
            "defaults -currentHost delete com.apple.dt.Xcode OverridingXCConfigPath".into(),
        ),
        (
            "read -g OverridingXCConfigPath".into(),
            "defaults delete -g OverridingXCConfigPath".into(),
        ),
        (
            "-currentHost read -g OverridingXCConfigPath".into(),
            "defaults -currentHost delete -g OverridingXCConfigPath".into(),
        ),
        (
            "read /Library/Preferences/com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
            "sudo defaults delete /Library/Preferences/com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
        ),
        (
            "read /Library/Preferences/com.apple.dt.Xcode OverridingXCConfigPath".into(),
            "sudo defaults delete /Library/Preferences/com.apple.dt.Xcode OverridingXCConfigPath".into(),
        ),
        (
            "read /Library/Preferences/.GlobalPreferences OverridingXCConfigPath".into(),
            "sudo defaults delete /Library/Preferences/.GlobalPreferences OverridingXCConfigPath".into(),
        ),
        (
            "read /Library/Managed Preferences/com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
            "sudo defaults delete '/Library/Managed Preferences/com.apple.dt.xcodebuild' OverridingXCConfigPath"
                .into(),
        ),
        (
            "read /Library/Managed Preferences/com.apple.dt.Xcode OverridingXCConfigPath".into(),
            "sudo defaults delete '/Library/Managed Preferences/com.apple.dt.Xcode' OverridingXCConfigPath".into(),
        ),
        (
            "read /Library/Managed Preferences/.GlobalPreferences OverridingXCConfigPath".into(),
            "sudo defaults delete '/Library/Managed Preferences/.GlobalPreferences' OverridingXCConfigPath".into(),
        ),
        (
            format!("read {managed}/com.apple.dt.xcodebuild OverridingXCConfigPath"),
            format!("sudo defaults delete '{managed}/com.apple.dt.xcodebuild' OverridingXCConfigPath"),
        ),
        (
            format!("read {managed}/com.apple.dt.Xcode OverridingXCConfigPath"),
            format!("sudo defaults delete '{managed}/com.apple.dt.Xcode' OverridingXCConfigPath"),
        ),
        (
            format!("read {managed}/.GlobalPreferences OverridingXCConfigPath"),
            format!("sudo defaults delete '{managed}/.GlobalPreferences' OverridingXCConfigPath"),
        ),
    ];
    let all: Vec<(String, String)> = super::routes(&user)
        .iter()
        .map(|r| (words("read", r).join(" "), delete(r)))
        .collect();
    assert_eq!(all, routes);
    let read_here = |(_, domain): &Route| {
        !domain.starts_with('/') || Path::new(&format!("{domain}.plist")).exists()
    };
    let mut asked = Vec::new();
    for (i, (route, (args, delete))) in super::routes(&user).iter().zip(&routes).enumerate() {
        let fake = FakeDefaults::new(&format!("set{i}"), args, "echo /x/ov.xcconfig; exit 0");
        let want = read_here(route).then(|| StoredDefault {
            path: "/x/ov.xcconfig".into(),
            delete: delete.clone(),
        });
        asked.extend(want.is_some().then(|| args.clone()));
        let got = lane_default(&fake.program(), me, ANSWERS).unwrap();
        assert_eq!(got, want, "{args}");
    }
    let fake = FakeDefaults::new("unset", "-", "exit 0");
    assert_eq!(lane_default(&fake.program(), me, ANSWERS).unwrap(), None);
    asked.sort();
    assert_eq!(fake.calls_of("defaults"), asked);
    let fails = "echo 'cfprefsd: connection invalid' >&2; exit 1";
    let fake = FakeDefaults::new("fails", &routes[3].0, fails);
    let e = lane_default(&fake.program(), me, ANSWERS)
        .unwrap_err()
        .to_string();
    assert_eq!(
        e,
        "defaults -currentHost read com.apple.dt.Xcode OverridingXCConfigPath failed: cfprefsd: connection invalid"
    );
    let dir = fake.0.clone();
    drop(fake);
    assert!(!dir.exists(), "the fake's folder outlived it");
}

/// The reads run at once: each read of this fake waits, up to 10 s, until all six of the domains' have started, then
/// marks that it saw them together. One read at a time would never see six, and would pass the 30 s bound in its wait;
/// at once, all mark.
/// The verdict waits on that condition, never on a clock (rule 16).
#[test]
fn the_reads_run_at_once() {
    let fake = FakeDefaults::with(
        "together",
        "d=$(dirname \"$0\"); : > \"$d/started.$$\"\nn=0\n\
         while [ \"$(ls \"$d\" | grep -c '^started')\" -lt 6 ] && [ $n -lt 200 ]; do sleep 0.05; n=$((n + 1)); done\n\
         [ \"$(ls \"$d\" | grep -c '^started')\" -ge 6 ] && : > \"$d/together.$$\"\n\
         echo 'The domain/default pair of (x, OverridingXCConfigPath) does not exist' >&2\nexit 1\n",
    );
    let domains = routes("u")[..6].to_vec();
    assert!(domains.iter().all(|(_, d)| !d.starts_with('/')));
    let got = read_all(&fake.program(), Path::new(PLUTIL), &domains, ANSWERS).unwrap();
    assert_eq!(got, vec![None; 6]);
    let together = std::fs::read_dir(&fake.0)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .is_ok_and(|e| e.file_name().to_string_lossy().starts_with("together"))
        })
        .count();
    assert_eq!(together, 6);
}

/// A `defaults` that does not answer within the bound, as a stuck cfprefsd would not, is a read that failed, so the
/// build is refused and never held: a fake whose `-g` read sleeps 30 s against a 0.2 s bound, two orders apart, judged
/// at 20 s (rule 16). On a loaded host an earlier read may be the one named; the verdict is the same.
#[test]
fn a_read_that_does_not_answer_in_time_refuses_the_build() {
    let fake = FakeDefaults::new("stuck", "read -g OverridingXCConfigPath", "exec sleep 30");
    let t0 = Instant::now();
    let e = lane_default(&fake.program(), this_uid(), Duration::from_millis(200))
        .unwrap_err()
        .to_string();
    assert!(e.ends_with(" failed: no answer within 200 ms"), "{e}");
    assert!(
        t0.elapsed() < Duration::from_secs(20),
        "the stuck read held the build"
    );
}

/// A read that fails stops the reads still running: here the `-g` read records its pid and sleeps 30 s, and the app
/// domain's read fails once that pid is recorded; when the error returns, the sleeper is already gone, killed and
/// reaped, never left to outlive the build's start. The verdict waits on the pid file, never on a clock (rule 16).
#[test]
fn a_failed_read_stops_the_reads_still_running() {
    let fake = FakeDefaults::with(
        "stops",
        "d=$(dirname \"$0\")\n\
         case \"$*\" in\n\
         'read -g OverridingXCConfigPath') echo $$ > \"$d/sleeper.tmp\"; mv \"$d/sleeper.tmp\" \"$d/sleeper.pid\"; exec sleep 30 ;;\n\
         'read com.apple.dt.xcodebuild OverridingXCConfigPath')\n\
           n=0; while [ ! -e \"$d/sleeper.pid\" ] && [ $n -lt 500 ]; do sleep 0.02; n=$((n + 1)); done\n\
           echo 'cfprefsd: connection invalid' >&2; exit 1 ;;\n\
         esac\n\
         echo 'The domain/default pair of (x, OverridingXCConfigPath) does not exist' >&2\nexit 1\n",
    );
    let e = lane_default(&fake.program(), this_uid(), ANSWERS)
        .unwrap_err()
        .to_string();
    assert!(e.ends_with("failed: cfprefsd: connection invalid"), "{e}");
    let pid: i32 = std::fs::read_to_string(fake.0.join("sleeper.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: kill(2) with signal 0 only asks whether the pid this test's fake recorded still exists.
    let alive = unsafe { libc::kill(pid, 0) };
    assert_ne!(alive, 0, "the sleeping read outlived the failed one");
}

#[cfg(target_os = "macos")]
#[test]
fn cf_path_matches_subprocess_read_all_on_this_mac() {
    let me = this_uid();
    let user = user_name(me).unwrap();
    let all = routes(&user);
    let cf = lane_default(Path::new(DEFAULTS_BIN), me, ANSWERS).unwrap();
    let sub = read_all(Path::new(DEFAULTS_BIN), Path::new(PLUTIL), &all, ANSWERS).unwrap();
    let sub = all.iter().zip(sub).find_map(|(route, path)| {
        path.map(|path| StoredDefault {
            path,
            delete: delete(route),
        })
    });
    assert_eq!(cf, sub);
}
