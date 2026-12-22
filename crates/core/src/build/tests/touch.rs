//! The changed files' times set to now before a passing cached build's second run (`Passed::touch`, `recover.rs`): a
//! file whose time cannot be set is named in the log and the build still runs once more, and a FIFO put in a changed
//! file's place is never waited on. And before any build, a file the last build read and restored since with an older
//! time gets its time set to now (`changed::restored`). Either way only where the runner may (`changed::touch`): a file
//! under the checkout, and one sharing its file with another name only once it is its own.

use super::restoring::{checkout, request_in, restored};
use super::*;
use crate::apppack::testrepo::{
    build_db, existing_input, file, modified, put_back, record, set_modified, HOUR,
};
use crate::build::changed::{Left, Passed, RestoreCounts};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, SystemTime};

/// A changed file whose time cannot be set, here one this user may not open, gets a line of its own right after the
/// line naming the changed file, and the build still runs once more.
#[tokio::test]
async fn a_changed_file_whose_time_cannot_be_set_is_named_and_the_build_runs_once_more() {
    let r = Rig::new("touch-unset").await;
    let env = r.env(true);
    let ws = checkout("touch-unset");
    let locked = file(&ws.join("Locked.h"), "#define LOCKED 1\n");
    set_modified(&locked, SystemTime::now() + HOUR);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    build_db(&env.derived_data, &[format!("N{}", locked.display())]);
    r.plan(&env, &["0 now first ok", "0 now second ok"]);
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&locked));
    assert_eq!(r.calls(&env).len(), 2);
    let log = fs::read_to_string(&res.log).unwrap();
    let f = locked.display();
    let changed = format!("draftvm: {f} changed while this cached build ran");
    let (_, after) = log.split_once(&changed).unwrap_or_else(|| panic!("{log}"));
    let unset = format!(
        "draftvm: the modification time of {f} could not be set to now: the next run may not compile again what \
         read it"
    );
    assert_eq!(after.lines().nth(1), Some(unset.as_str()), "{log}");
}

/// A FIFO put in a changed file's place since the question is opened without waiting for a writer and named, and so
/// is a file gone since; the regular file beside them gets its time. The log's line names the first of the three and
/// counts the two after it.
#[test]
fn a_fifo_or_a_gone_file_in_a_changed_files_place_is_named_and_never_waited_on() {
    let d = scratch("touch-fifo").canonicalize().unwrap();
    let (fifo, gone, plain) = (d.join("fifo.h"), d.join("gone.h"), d.join("plain.h"));
    let made = crate::one_spawn::status(std::process::Command::new("mkfifo").arg(&fifo));
    assert!(made.unwrap().success());
    fs::write(&plain, "#pragma once\n").unwrap();
    set_modified(&plain, SystemTime::now() + HOUR);
    let passed = Passed::Changed {
        first: fifo.clone(),
        more: vec![gone.clone(), plain.clone()],
    };
    let named = format!(
        "{} (and 2 more files it read) changed while",
        fifo.display()
    );
    let (line, _) = passed.said(false).unwrap();
    assert!(line.starts_with(&named), "{line}");
    let left = passed.touch(|| Some(d.clone()));
    // A file gone is found as the touch sorts the files, before it opens any, so it comes first.
    let want = Left {
        checkout: Some(d.clone()),
        unset: vec![gone, fifo],
        shared: Vec::new(),
        outside: Vec::new(),
    };
    assert_eq!(left, Some(want));
    assert!(modified(&plain) < SystemTime::now() + HOUR / 2);
}

/// A header the last build read, then restored with other bytes and a time older than that build, reaches xcodebuild
/// with its time set to now, in a cached build and in one that runs uncached, and the log names it; its bytes stay
/// the restored ones. Change times cannot be set: the header is made, then the last build's database, then the
/// restore.
#[tokio::test]
async fn a_header_restored_with_an_older_time_since_the_last_build_reaches_xcodebuild_with_a_new_time(
) {
    for cached in [true, false] {
        let r = Rig::new(&format!("touch-restored-{cached}")).await;
        let env = r.env(cached);
        let ws = checkout(&format!("touch-restored-{cached}"));
        let (header, ended) = restored(&env, &ws.join("Kit.h"));
        let other = file(&ws.join("Other.h"), "#define O 1\n");
        set_modified(&other, ended - HOUR);
        let keys = [
            format!("N{}", header.display()),
            format!("N{}", other.display()),
        ];
        build_db(&env.derived_data, &keys);
        set_modified(
            &env.derived_data
                .join("Build/Intermediates.noindex/XCBuildData/build.db"),
            ended,
        );
        fs::write(&other, "#define O 2\n").unwrap();
        set_modified(&other, ended - HOUR);
        r.plan(&env, &[&format!("0 stat:{} done", header.display())]);
        let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
            .await
            .unwrap();
        assert!(res.ok, "cached {cached}");
        let seen = env.derived_data.parent().unwrap().join("fake-stat");
        let at_start = modified(&seen);
        assert!(
            at_start > ended,
            "cached {cached}: {at_start:?} against {ended:?}"
        );
        assert_eq!(fs::read_to_string(&header).unwrap(), "#define K 2\n");
        let log = fs::read_to_string(&res.log).unwrap();
        let line = format!(
            "draftvm: {} (and 1 more file it read) changed after the last build began, its modification time left \
             older than that start",
            header.display()
        );
        assert!(log.contains(&line), "cached {cached}: {log}");
        // the mark is this build's start, taken before the touch, so the next build's boundary is before it
        let mark = modified(&env.derived_data.join(crate::build::changed::STARTED));
        assert!(mark < modified(&header), "cached {cached}");
        // The fake's database keeps no records: the file is named by the change-time rule alone, and counted so.
        let counts = RestoreCounts {
            files: 2,
            same: 0,
            unrecorded: 2,
            left: 0,
        };
        assert_eq!(res.restored, Some(counts), "cached {cached}");
    }
}

/// Restored files whose times stay as they were, here one this user may not open and one outside the checkout, are
/// each named on a line of their own after the line naming what was restored, counted in `--json`'s `left`, and the
/// build still runs.
#[tokio::test]
async fn a_restored_file_whose_time_cannot_be_set_is_named_and_the_build_runs() {
    let r = Rig::new("touch-restored-unset").await;
    let env = r.env(true);
    let ws = checkout("touch-restored-unset");
    let locked = file(&ws.join("Locked.h"), "#define L 1\n");
    let away = scratch("touch-restored-unset-away").canonicalize().unwrap();
    let away = file(&away.join("Away.h"), "#define A 1\n");
    for f in [&locked, &away] {
        set_modified(f, SystemTime::now() - HOUR);
    }
    std::thread::sleep(Duration::from_millis(50));
    let keys = [&locked, &away].map(|f| format!("N{}", f.display()));
    build_db(&env.derived_data, &keys);
    std::thread::sleep(Duration::from_millis(50));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&away, fs::Permissions::from_mode(0o600)).unwrap();
    r.plan(&env, &["0 now done"]);
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(res.ok);
    let counts = RestoreCounts {
        files: 2,
        same: 0,
        unrecorded: 2,
        left: 2,
    };
    assert_eq!(res.restored, Some(counts));
    let log = fs::read_to_string(&res.log).unwrap();
    let (_, after) = log
        .split_once("changed after the last build began")
        .unwrap_or_else(|| panic!("{log}"));
    let unset = format!(
        "draftvm: the modification time of {} could not be set to now: the next run may not compile again what \
         read it",
        locked.display()
    );
    let outside = format!(
        "draftvm: the modification time of {} was left as it was: each is outside the checkout {} (a package \
         store's, another checkout's or the system's file, which other builds read too): the next run may not \
         compile again what read it",
        away.display(),
        ws.display()
    );
    let lines: Vec<&str> = after.lines().skip(1).take(2).collect();
    assert_eq!(lines, [unset.as_str(), outside.as_str()], "{log}");
}

/// Runs a build of the project in `ws` with `env` whose fake xcodebuild waits (its plan's first line is `wait`), and
/// while it waits restores `header` with other bytes and a time an hour older than now: a restore inside the last
/// build's window, as the fake writes the kept tree's database at its end, as llbuild does. Returns the build and when
/// the restore was made.
async fn restored_while_it_ran(
    r: &Rig,
    ws: &Path,
    env: &Env,
    header: &Path,
) -> (BuildResult, SystemTime) {
    let dir = env.derived_data.parent().unwrap().to_path_buf();
    let (c, env2, req) = (r.cache.clone(), env.clone(), request_in(r, ws));
    let running =
        tokio::spawn(async move { run(Path::new(FAKE), &req, &env2, &c, false).await.unwrap() });
    let t0 = std::time::Instant::now();
    while !fs::exists(dir.join("fake-started")).unwrap() {
        assert!(
            !running.is_finished(),
            "the build ended before the fake started"
        );
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "the fake never started"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let at = SystemTime::now();
    put_back(header, "#define K 2\n", at - HOUR);
    fs::write(dir.join("fake-go"), b"").unwrap();
    (running.await.unwrap(), at)
}

/// A header of the checkout `ws` the build reads, an hour old in both its times, in the kept tree's database.
fn old_header(env: &Env, ws: &Path) -> PathBuf {
    let header = file(&ws.join("Kit.h"), "#define K 1\n");
    set_modified(&header, SystemTime::now() - HOUR);
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    header
}

/// A restore whose change time falls inside the last build's window (a `cp -p` of another version while xcodebuild
/// ran), its time older than that build's start: an uncached build has no retry, so the next build is the one that
/// must get it with a new time, its boundary the last build's start and not its database's last write.
#[tokio::test]
async fn a_restore_while_an_uncached_build_ran_reaches_the_next_build_with_a_new_time() {
    let r = Rig::new("touch-window-uncached").await;
    let env = r.env(false);
    let ws = checkout("touch-window-uncached");
    let header = old_header(&env, &ws);
    r.plan(
        &env,
        &[
            "0 wait first",
            &format!("0 stat:{} second", header.display()),
        ],
    );
    let (first, at) = restored_while_it_ran(&r, &ws, &env, &header).await;
    assert!(first.ok && first.retried.is_none());
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ok);
    let seen = env.derived_data.parent().unwrap().join("fake-stat");
    let at_start = modified(&seen);
    assert!(at_start > at, "{at_start:?} against the restore at {at:?}");
}

/// The same restore while a cached build runs is caught by that build's own question (`changed_during` asks the later
/// of a file's two times, so a change time inside the build counts): it runs once more, the header named.
#[tokio::test]
async fn a_restore_while_a_cached_build_ran_is_caught_by_its_own_question() {
    let r = Rig::new("touch-window-cached").await;
    let env = r.env(true);
    let ws = checkout("touch-window-cached");
    let header = old_header(&env, &ws);
    r.plan(&env, &["0 wait first", "0 now second"]);
    let (res, _) = restored_while_it_ran(&r, &ws, &env, &header).await;
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&header));
    assert_eq!(r.calls(&env).len(), 2);
}

/// `pod install`'s shape through the runner: a header link the last build read, remade since to the same unchanged
/// file, which llbuild recorded: the change-time rule names it, its record leaves it out, nothing is touched or logged,
/// and `--json` counts it as `same`.
#[tokio::test]
async fn a_remade_link_to_a_file_as_recorded_is_left_and_counted_as_same() {
    let r = Rig::new("touch-same").await;
    let env = r.env(true);
    let ws = checkout("touch-same");
    let real = file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n");
    set_modified(&real, SystemTime::now() - HOUR);
    let link = ws.join("ios/Pods/Headers/Kit.h");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let key = format!("N{}", link.display());
    build_db(&env.derived_data, std::slice::from_ref(&key));
    record(
        &env.derived_data,
        &key,
        &existing_input(&fs::metadata(&link).unwrap()),
    );
    std::thread::sleep(Duration::from_millis(50));
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let before = modified(&real);
    r.plan(&env, &["0 now done"]);
    let res = run(Path::new(FAKE), &request_in(&r, &ws), &env, &r.cache, false)
        .await
        .unwrap();
    assert!(res.ok);
    let counts = RestoreCounts {
        files: 0,
        same: 1,
        unrecorded: 0,
        left: 0,
    };
    assert_eq!(res.restored, Some(counts));
    assert_eq!(modified(&real), before);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("changed after the last build began"), "{log}");
}
