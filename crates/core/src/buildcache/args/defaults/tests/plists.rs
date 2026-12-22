//! The places named by a path: a missing plist costs no process, one that exists is read and linted, a lint is bounded
//! and stopped as the reads are, and a plist this user cannot open and parse refuses the build.

use super::*;

/// `defaults read <path>` reads `<path>.plist` and nothing else, not a file at `<path>` itself, so a place whose
/// plist is missing answers "does not exist" unread and costs no process; a place whose plist exists is read and
/// linted, and a domain is always read.
#[test]
fn a_place_whose_plist_is_missing_costs_no_process_and_one_that_exists_is_read_and_linted() {
    let fake = FakeDefaults::with(
        "skip",
        "echo \"$*\" >> \"$0.calls\"\n\
         case \"$*\" in\n\
         \"read $(dirname \"$0\")/present OverridingXCConfigPath\") echo /x/ov.xcconfig; exit 0 ;;\n\
         esac\n\
         echo 'The domain/default pair of (x, OverridingXCConfigPath) does not exist' >&2\nexit 1\n",
    );
    let lint = fake.tool("plutil", "echo \"$*\" >> \"$0.calls\"\n");
    let d = fake.0.display().to_string();
    std::fs::write(fake.0.join("present.plist"), "").unwrap();
    std::fs::write(fake.0.join("missing"), "").unwrap(); // not `missing.plist`, so `defaults` would not read it
    let routes: Vec<Route> = ["-g", "present", "missing"]
        .into_iter()
        .map(|p| {
            (
                "",
                if p == "-g" {
                    p.into()
                } else {
                    format!("{d}/{p}")
                },
            )
        })
        .collect();
    let got = read_all(&fake.program(), &lint, &routes, ANSWERS).unwrap();
    assert_eq!(got, [None, Some("/x/ov.xcconfig".into()), None]);
    let read = |place: &str| format!("read {place} {OVERRIDING_DEFAULT}");
    assert_eq!(
        fake.calls_of("defaults"),
        [read("-g"), read(&format!("{d}/present"))]
    );
    assert_eq!(
        fake.calls_of("plutil"),
        [format!("-lint {d}/present.plist")]
    );
}

/// The lint is bounded and stopped as the reads are: a lint that does not answer, here one that records its pid and
/// sleeps 30 s against a 1 s bound, refuses the build within the bound, judged at 20 s (rule 16), and is gone, killed
/// and reaped, when the error returns. On a loaded host the read beside it may be the one named; the verdict is the
/// same.
#[test]
fn a_lint_that_does_not_answer_in_time_refuses_the_build_and_is_stopped() {
    let fake = FakeDefaults::new("stucklint", "-", "exit 0");
    let lint = fake.tool(
        "plutil",
        "d=$(dirname \"$0\"); echo $$ > \"$d/lint.tmp\"; mv \"$d/lint.tmp\" \"$d/lint.pid\"; exec sleep 30\n",
    );
    std::fs::write(fake.0.join("place.plist"), "").unwrap();
    let route: Route = ("", fake.0.join("place").display().to_string());
    let t0 = Instant::now();
    let e = read_all(&fake.program(), &lint, &[route], Duration::from_secs(1))
        .unwrap_err()
        .to_string();
    assert!(e.ends_with(" failed: no answer within 1000 ms"), "{e}");
    assert!(
        t0.elapsed() < Duration::from_secs(20),
        "the stuck lint held the build"
    );
    if let Ok(pid) = std::fs::read_to_string(fake.0.join("lint.pid")) {
        let pid: i32 = pid.trim().parse().unwrap();
        // SAFETY: kill(2) with signal 0 only asks whether the pid this test's fake recorded still exists.
        let alive = unsafe { libc::kill(pid, 0) };
        assert_ne!(alive, 0, "the stuck lint outlived the build's refusal");
    }
}

/// A place named by its path is read by `defaults` from `<path>.plist`, and `defaults` answers "does not exist" alike
/// for a plist that is missing, one this user cannot open, one in a folder it cannot search and one that is not a
/// plist, while xcodebuild may read the first two through root's cfprefsd. So each plist that exists, or whose
/// existence this user cannot tell, must open and parse as this user, or the build is refused, naming it; a missing
/// one and one that parses are read as `defaults` answers. Here `defaults` is a fake that says "does not exist" to
/// every read, as the real one does to all four, and `plutil` is the host's.
#[cfg(target_os = "macos")]
#[test]
fn a_plist_this_user_cannot_open_and_parse_refuses_the_build() {
    let fake = FakeDefaults::new("plists", "-", "exit 0");
    let d = fake.0.clone();
    let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
                 <key>Other</key><string>x</string></dict></plist>\n";
    for name in ["ok", "noperm", "locked/in"] {
        std::fs::create_dir_all(d.join(name).parent().unwrap()).unwrap();
        std::fs::write(d.join(format!("{name}.plist")), plist).unwrap();
    }
    std::fs::write(d.join("garbage.plist"), "not a plist\n").unwrap();
    let mode = |p: &str, m: u32| {
        std::fs::set_permissions(d.join(p), std::fs::Permissions::from_mode(m)).unwrap()
    };
    mode("noperm.plist", 0o000);
    mode("locked", 0o000);
    let _unlock = Unlock(d.join("locked")); // dropped before `fake`, so its folder goes on a failure too
    let read = |name: &str| {
        let route: Route = ("", d.join(name).display().to_string());
        read_all(&fake.program(), Path::new(PLUTIL), &[route], ANSWERS).map_err(|e| e.to_string())
    };
    let got: Vec<_> = ["ok", "missing", "noperm", "locked/in", "garbage"]
        .into_iter()
        .map(read)
        .collect();
    assert_eq!(got[..2], [Ok(vec![None]), Ok(vec![None])]);
    for (bad, got) in ["noperm", "locked/in", "garbage"].iter().zip(&got[2..]) {
        let named = format!("{}/{bad}.plist", d.display());
        assert!(
            got.as_ref().is_err_and(|e| e.contains(&named)),
            "{bad}: {got:?}"
        );
    }
}

/// A plist in a folder this user cannot search is neither found nor missing: `plists` refuses it by name, where a
/// missing one is left out and one that exists is listed. `plists` alone, with no `plutil`, so it holds on Linux too,
/// where the mutation job runs and the test above does not.
#[test]
fn a_plist_whose_existence_this_user_cannot_tell_is_refused_by_name() {
    let fake = FakeDefaults::new("untold", "-", "exit 0");
    let d = fake.0.clone();
    std::fs::create_dir_all(d.join("locked")).unwrap();
    for name in ["ok", "locked/in"] {
        std::fs::write(d.join(format!("{name}.plist")), "").unwrap();
    }
    std::fs::set_permissions(d.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let _unlock = Unlock(d.join("locked")); // dropped before `fake`, so its folder goes on a failure too
    let at = |name: &str| d.join(name).display().to_string();
    let found = |names: &[&str]| {
        let place = |n: &&str| ("", if *n == "-g" { "-g".into() } else { at(n) }); // a domain names no path
        let routes: Vec<Route> = names.iter().map(place).collect();
        plists(&routes)
    };
    assert_eq!(
        found(&["-g", "ok", "missing"]),
        Ok(vec![format!("{}.plist", at("ok"))])
    );
    let refused = found(&["ok", "locked/in"]);
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.contains(&format!("{}.plist", at("locked/in")))),
        "{refused:?}"
    );
}

/// A folder a test made unsearchable, made searchable again when this drops, so the fake's folder can be removed
/// whether the test passes or panics (a mutant's run left one behind, mode 000, before this).
struct Unlock(PathBuf);

impl Drop for Unlock {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}
