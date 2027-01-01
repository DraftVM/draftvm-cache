//! react-native-config's `/tmp/envfile`: the build user's own file refuses nothing. While anyone else's
//! is at the lane's `envfile` path no build runs, cached or not: `off (envfile_refused)` and the log's one `draftvm:` line
//! names the file; once it goes, the build runs. One that is there at any time of a build makes it no pass.

use super::*;
use crate::build::envfile::{check, wait, Place, Seen, Watch};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::time::Duration;

fn at(path: &Path) -> Place {
    path.to_path_buf().into()
}

/// A user the test's files do not belong to.
fn another() -> u32 {
    crate::tests::uid() + 1
}

/// The build user's own file, there before or written by a pre-action, refuses nothing: two builds in a row pass, and
/// each says the file was there, so neither product becomes a pack.
#[tokio::test]
async fn the_build_users_own_file_refuses_no_build() {
    let r = Rig::new("envfile-own").await;
    let plant = format!("0 plant:{} done", r.envfile().display());
    for cached in [true, false] {
        let _ = fs::remove_file(r.envfile());
        for build in ["first", "second"] {
            let env = r.env(cached);
            r.plan(&env, &[&plant]);
            let res = r.run(&env, &["build"]).await;
            let log = fs::read_to_string(&res.log).unwrap();
            assert!(
                res.ok && res.envfile_read,
                "{build}, cached {cached}: {log}"
            );
            assert_ne!(res.cache.status.label(), "off (envfile_refused)");
        }
    }
    fs::remove_file(r.envfile()).unwrap();
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    assert!(!r.run(&env, &["build"]).await.envfile_read);
}

#[tokio::test]
async fn a_planted_envfile_refuses_every_build_before_xcodebuild_runs() {
    let mut r = Rig::new("envfile").await;
    r.cache.uid = another();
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
            "draftvm: {} is another user's (uid {}): ",
            r.envfile().display(),
            crate::tests::uid()
        );
        assert!(log.starts_with(&want), "{log}");
        assert!(log.contains("ENVFILE"), "{log}");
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

/// The build user's own is accepted only as a plain file no one else writes or placed: a link, a folder, a file others
/// may write, a second name of a file and a path that cannot be read (a file where its folder would be) all refuse, and
/// say why.
#[test]
fn only_a_plain_file_of_the_build_user_is_accepted() {
    let d = crate::tests::scratch("envfile-check");
    let named = |name: &str| d.join(name);
    let uid = crate::tests::uid();
    assert_eq!(check(&at(&named("none")), uid), Ok(Seen::Nothing));
    fs::write(named("own"), ".env\n").unwrap();
    fs::set_permissions(named("own"), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(check(&at(&named("own")), uid), Ok(Seen::Own));
    fs::create_dir(named("folder")).unwrap();
    symlink(named("own"), named("link")).unwrap();
    symlink(named("no-such-file"), named("dangling")).unwrap();
    fs::write(named("open"), "").unwrap();
    fs::set_permissions(named("open"), fs::Permissions::from_mode(0o666)).unwrap();
    fs::write(named("named"), "").unwrap();
    fs::hard_link(named("named"), named("twice")).unwrap();
    for (name, said) in [
        ("folder", " is no regular file (uid "),
        ("link", " is no regular file (uid "),
        ("dangling", " is no regular file (uid "),
        ("open", " is writable by other users (uid "),
        (
            "twice",
            " is a file with a second name, which any user can give it (uid ",
        ),
        ("own/envfile", " cannot be checked ("),
    ] {
        let why = check(&at(&named(name)), uid).unwrap_err();
        assert!(
            why.starts_with(&format!("{}{said}", named(name).display())),
            "{why}"
        );
    }
    let why = check(&at(&named("own")), another()).unwrap_err();
    assert!(why.contains(" is another user's (uid "), "{why}");
}

/// Another user's build may delete its file as it ends, so one that came and went while xcodebuild ran is still seen.
#[test]
fn a_file_that_came_and_went_during_the_build_is_seen() {
    let path = crate::tests::scratch("envfile-watch").join("envfile");
    for (uid, seen) in [(crate::tests::uid(), Ok(Seen::Own)), (another(), Err(()))] {
        let watch = Watch::start(at(&path), uid).unwrap();
        fs::write(&path, ".env\n").unwrap();
        std::thread::sleep(Duration::from_secs(2));
        fs::remove_file(&path).unwrap();
        assert_eq!(watch.end().map_err(|_| ()), seen);
    }
    let watch = Watch::start(at(&path), another()).unwrap();
    assert_eq!(watch.end(), Ok(Seen::Nothing));
}

/// Another user's file is waited for up to the limit; one's own, or none, is not.
#[tokio::test]
async fn another_users_file_is_waited_out_within_the_limit() {
    let path = crate::tests::scratch("envfile-wait").join("envfile");
    let long = Duration::from_secs(60);
    assert_eq!(wait(&at(&path), another(), long).await, None);
    fs::write(&path, ".env\n").unwrap();
    assert_eq!(wait(&at(&path), crate::tests::uid(), long).await, None);
    let said = wait(&at(&path), another(), Duration::from_millis(300)).await;
    assert!(said.unwrap().contains(" was another user's: waited 0."));
    assert!(path.exists() && check(&at(&path), another()).is_err());
    let (gone, began) = (path.clone(), std::time::Instant::now());
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        fs::remove_file(gone).unwrap();
    });
    assert!(wait(&at(&path), another(), long).await.is_some());
    // Read before the join: a wait that waited for nothing answers while the file is still there.
    assert_eq!(check(&at(&path), another()), Ok(Seen::Nothing));
    assert!(began.elapsed() < long, "it waited past the file's end");
    other.join().unwrap();
}

/// A file that appears at the path while xcodebuild runs (another user writing it, here the
/// fake's `plant:` step) may have chosen the build's env file, so the build is no pass though xcodebuild exited 0:
/// `ok: false`, `off (envfile_refused)`, no clean time kept, and the log's last line says the file appeared during the
/// build and names its owner. Cached or not, and after the uncached rebuild or the same build's second run too.
#[tokio::test]
async fn an_envfile_that_appears_during_the_build_makes_it_no_pass() {
    let mut r = Rig::new("envfile-during").await;
    r.cache.uid = another();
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
        let want = format!(
            "draftvm: {} is another user's (uid {}) during the build: ",
            r.envfile().display(),
            crate::tests::uid()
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

/// A path that cannot be read after the build (here a file planted where its folder would be, ENOTDIR) is no pass
/// too, and the line says only that the check failed, never that a file appeared: the log's last line says it could not
/// be checked.
#[tokio::test]
async fn a_path_that_cannot_be_checked_after_the_build_makes_it_no_pass() {
    let mut r = Rig::new("envfile-unreadable").await;
    let folder = r.root.join("sub");
    r.cache.envfile = Some(folder.join("envfile").into());
    let env = r.env(false);
    r.plan(&env, &[&format!("0 plant:{} done", folder.display())]);
    let res = r.run(&env, &["build"]).await;
    assert_eq!(r.calls(&env).len(), 1);
    assert!(!res.ok);
    assert_eq!(res.cache.status.label(), "off (envfile_refused)");
    let log = fs::read_to_string(&res.log).unwrap();
    let want = format!("draftvm: {} cannot be checked (", r.envfile().display());
    assert!(
        log.lines().last().unwrap_or_default().starts_with(&want),
        "{log}"
    );
    let line = result_line(&res, &Times::default());
    assert!(line.ends_with(RAN_THEN_FAILED), "{line}");
    fs::remove_file(&folder).unwrap();
}

/// A lane given no envfile path, a runner no other user shares, checks nothing: a file at
/// the path a host's lane checks, there as the build starts or planted during it, refuses no build, cached or not, and
/// no log names it. It skips that check alone: the agent's arguments are still refused.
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
