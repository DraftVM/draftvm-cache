//! react-native-config's `/tmp/envfile`: while anything but the user's own file is at the lane's `envfile` path, no
//! build runs, cached or
//! not: `off (envfile_refused)` and the log's one `draftvm:` line names the file; once it goes, the build runs. One
//! that appears during a build makes that build no pass.

use super::*;
use crate::build::envfile::{check, during};

#[tokio::test]
async fn a_planted_envfile_refuses_every_build_before_xcodebuild_runs() {
    let mut r = Rig::new("envfile").await;
    r.cache.uid += 1; // the file planted below is then another user's
    fs::write(r.envfile(), ".env.another-session\n").unwrap();
    for cached in [true, false] {
        let env = r.env(cached);
        r.plan(&env, &["0 now done"]);
        let res = r.run(&env, &["build", "ARCHS=x86_64"]).await;
        assert!(!res.ok, "cached {cached}");
        assert!(
            r.calls(&env).is_empty(),
            "xcodebuild ran: {:?}",
            r.calls(&env)
        );
        assert_eq!(res.cache.status.label(), "off (envfile_refused)");
        assert_eq!(res.overridden, ["ARCHS"]);
        let log = fs::read_to_string(&res.log).unwrap();
        let want = format!(
            "draftvm: {} exists, owned by uid {}: ",
            r.envfile().display(),
            crate::tests::uid()
        );
        assert!(log.starts_with(&want), "{log}");
        assert!(log.contains("ENVFILE"), "{log}");
        assert!(
            log.contains("a build without react-native-config too"),
            "{log}"
        );
        assert_eq!(log.lines().count(), 1, "{log}");
        let line = result_line(&res, &Times::default());
        assert!(
            line.ends_with("; no xcodebuild ran; keep DerivedData"),
            "{line}"
        );
    }
    // The envfile is checked first: arguments the args check would refuse too (an option left without its value) are
    // refused for the file, which no argument of the agent can fix.
    let env = r.env(true);
    let res = r.run(&env, &["build", "-sdk"]).await;
    assert_eq!(res.cache.status.label(), "off (envfile_refused)");
    // A link counts, even to nothing: the session that made it can point it at a file whenever it likes.
    fs::remove_file(r.envfile()).unwrap();
    std::os::unix::fs::symlink(r.root.join("no-such-file"), r.envfile()).unwrap();
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    assert!(!r.run(&env, &["build"]).await.ok, "a dangling link built");
    fs::remove_file(r.envfile()).unwrap();
    let res = r.run(&env, &["build"]).await;
    assert!(res.ok, "with the file gone the build runs");
    assert_eq!(r.calls(&env).len(), 1);
}

/// A folder at the path refuses too, and a path that cannot be checked (a file where its folder would be, ENOTDIR to
/// every user, root's too) refuses and says so, since a check whose input is unreadable fails, before the build and
/// after it.
#[test]
fn a_folder_at_the_path_or_a_path_that_cannot_be_checked_refuses() {
    let (d, uid) = (crate::tests::scratch("envfile-check"), crate::tests::uid());
    assert_eq!(check(&d.join("envfile"), uid), Ok(()));
    fs::create_dir(d.join("envfile")).unwrap();
    let why = check(&d.join("envfile"), uid).unwrap_err();
    let want = format!("{} exists, owned by uid ", d.join("envfile").display());
    assert!(why.starts_with(&want), "{why}");
    fs::write(d.join("plain"), b"").unwrap();
    let why = check(&d.join("plain/envfile"), uid).unwrap_err();
    let want = format!("{} cannot be checked (", d.join("plain/envfile").display());
    assert!(why.starts_with(&want), "{why}");
    // After the build the same: nothing is a pass, a folder appeared, an unreadable path refuses.
    assert_eq!(during(&d.join("none"), uid), Ok(()));
    let why = during(&d.join("envfile"), uid).unwrap_err();
    assert!(
        why.contains("appeared during the build, owned by uid"),
        "{why}"
    );
    // A link to nothing counts after the build as before it: its owner can point it at a file whenever it likes.
    std::os::unix::fs::symlink(d.join("no-such-file"), d.join("link")).unwrap();
    let why = during(&d.join("link"), uid).unwrap_err();
    assert!(why.contains("appeared during the build"), "{why}");
    let why = during(&d.join("plain/envfile"), uid).unwrap_err();
    let want = format!(
        "{} cannot be checked after the build (",
        d.join("plain/envfile").display()
    );
    assert!(why.starts_with(&want), "{why}");
}

/// `ok: false`, `off (envfile_refused)`, no clean time kept, and the log's last line says the file appeared during
/// the build and names its owner. Cached or not, and after the uncached rebuild or the same build's second run too.
#[tokio::test]
async fn an_envfile_that_appears_during_the_build_makes_it_no_pass() {
    let mut r = Rig::new("envfile-during").await;
    r.cache.uid += 1; // the file planted below is then another user's
    let plant = format!("plant:{}", r.envfile().display());
    let changed = super::changed::header(&r.root.join("src/Sample/Gen.h"), true);
    for (cached, plan) in [
        (true, vec![format!("0 {plant} done")]),
        (false, vec![format!("0 {plant} done")]),
        (
            true,
            vec![
                "65 now error: CAS error".to_string(),
                format!("0 {plant} rebuilt"),
            ],
        ),
        (
            true,
            vec![
                super::changed::error_in(&changed),
                format!("0 {plant} retried"),
            ],
        ),
    ] {
        let _ = fs::remove_file(r.envfile());
        let env = r.env(cached);
        let _ = fs::remove_dir_all(&env.derived_data);
        fs::create_dir_all(&env.derived_data).unwrap();
        r.plan(&env, &plan.iter().map(String::as_str).collect::<Vec<_>>());
        let res = r.run(&env, &["build"]).await;
        assert_eq!(r.calls(&env).len(), plan.len(), "{plan:?}");
        assert!(!res.ok, "{plan:?}");
        assert_eq!(
            res.cache.status.label(),
            "off (envfile_refused)",
            "{plan:?}"
        );
        assert_eq!(times(&env.derived_data), Times::default(), "{plan:?}");
        let log = fs::read_to_string(&res.log).unwrap();
        let last = log.lines().last().unwrap_or_default();
        let owner = format!("owned by uid {}", crate::tests::uid());
        let want = format!(
            "draftvm: {} appeared during the build, {owner}: ",
            r.envfile().display()
        );
        assert!(last.starts_with(&want), "{log}");
        // xcodebuild ran, so the line never says it did not: the agent reads the line, not the log.
        let line = result_line(&res, &Times::default());
        assert!(line.ends_with(RAN_THEN_FAILED), "{line}");
    }
    fs::remove_file(r.envfile()).unwrap();
}

/// The line of a build whose envfile check failed after xcodebuild ran, whatever made it fail.
const RAN_THEN_FAILED: &str = "; xcodebuild ran, then the envfile check failed: no pass, and the next build is refused while it fails; keep DerivedData";

/// The user's own file refuses nothing, there as the build starts or written by the build (a scheme's pre-action, as
/// react-native-config documents), cached or not; the same file is refused when another user owns it.
#[tokio::test]
async fn the_users_own_envfile_refuses_no_build() {
    let r = Rig::new("envfile-own").await;
    let plant = format!("0 plant:{} done", r.envfile().display());
    for cached in [true, false] {
        for (before, plan) in [(true, "0 now done"), (false, plant.as_str())] {
            let _ = fs::remove_file(r.envfile());
            if before {
                fs::write(r.envfile(), ".env.staging\n").unwrap();
            }
            let env = r.env(cached);
            r.plan(&env, &[plan]);
            let res = r.run(&env, &["build"]).await;
            assert!(res.ok, "cached {cached}, {plan}");
            assert_ne!(res.cache.status.label(), "off (envfile_refused)");
            assert!(r.envfile().exists(), "cached {cached}, {plan}");
        }
    }
    let uid = crate::tests::uid();
    assert_eq!(check(r.envfile(), uid), Ok(()));
    assert!(check(r.envfile(), uid + 1).is_err());
    fs::remove_file(r.envfile()).unwrap();
}

#[tokio::test]
async fn a_path_that_cannot_be_checked_after_the_build_makes_it_no_pass() {
    let mut r = Rig::new("envfile-unreadable").await;
    let folder = r.root.join("sub");
    r.cache.envfile = Some(folder.join("envfile"));
    let env = r.env(false);
    r.plan(&env, &[&format!("0 plant:{} done", folder.display())]);
    let res = r.run(&env, &["build"]).await;
    assert_eq!(r.calls(&env).len(), 1);
    assert!(!res.ok);
    assert_eq!(res.cache.status.label(), "off (envfile_refused)");
    let log = fs::read_to_string(&res.log).unwrap();
    let want = format!(
        "draftvm: {} cannot be checked after the build (",
        r.envfile().display()
    );
    assert!(
        log.lines().last().unwrap_or_default().starts_with(&want),
        "{log}"
    );
    let line = result_line(&res, &Times::default());
    assert!(line.ends_with(RAN_THEN_FAILED), "{line}");
    fs::remove_file(&folder).unwrap();
}

/// A lane given no envfile path, a runner no other user shares, checks nothing: a file at the path a host's lane
/// checks, there as the build starts or planted during it, refuses no build, cached or not, and no log names it. It
/// skips that check alone: the agent's arguments are still refused.
#[tokio::test]
async fn a_lane_without_an_envfile_path_checks_nothing() {
    let mut r = Rig::new("no-guard").await;
    let would_be = r.envfile().to_path_buf();
    r.cache.envfile = None;
    let plant = format!("0 plant:{} done", would_be.display());
    for cached in [true, false] {
        for (before, plan) in [(true, "0 now done"), (false, plant.as_str())] {
            let _ = fs::remove_file(&would_be);
            if before {
                fs::write(&would_be, ".env.another-session\n").unwrap();
            }
            let env = r.env(cached);
            r.plan(&env, &[plan]);
            let res = r.run(&env, &["build"]).await;
            let log = fs::read_to_string(&res.log).unwrap();
            assert!(res.ok, "cached {cached}, {plan}: {log}");
            assert_eq!(r.calls(&env).len(), 1, "cached {cached}, {plan}");
            assert_ne!(res.cache.status.label(), "off (envfile_refused)");
            assert!(!log.contains("react-native-config"), "{log}");
            assert!(would_be.exists(), "cached {cached}, {plan}");
        }
    }
    // None skips the envfile check alone: the agent's arguments are still checked.
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    let res = r.run(&env, &["build", "-sdk"]).await;
    assert_eq!(res.cache.status.label(), "off (args_refused)");
    assert!(r.calls(&env).is_empty(), "xcodebuild ran");
    fs::remove_file(&would_be).unwrap();
}
