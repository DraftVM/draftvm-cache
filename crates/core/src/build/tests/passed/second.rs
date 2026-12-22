//! The second run's own question (`recover.rs`' `after_the_second`): what changed while it ran has its time moved.

use super::*;

/// A file the agent saves while the second run compiles it may keep its object built from the bytes before the save,
/// llbuild keeping the new stat, and the next build asks only of what moved after its own start: the second run's own
/// question moves its time to now, so the next build runs every task that read it, and runs nothing more itself. Here
/// the first run rewrites one header and the second another.
#[tokio::test]
async fn a_file_changed_during_the_second_run_has_its_time_moved_after_it_and_no_third_run() {
    let w = World::new("passed-second").await;
    let r = &w.r;
    let env = r.env(true);
    let gen = w.header("Gen.h", "a");
    let saved = w.header("Saved.h", "b");
    read(&env, &[&gen, &saved]);
    r.plan(
        &env,
        &[
            &plant(&gen, "first ok"),
            &plant(&saved, "second ok"),
            "0 now never",
        ],
    );
    let res = w.build(&env).await;
    assert!(res.ok);
    assert_eq!(res.retried.as_ref(), Some(&gen));
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    let said = format!(
        "draftvm: {} changed while this cached build ran once more: each such file's time is set to now, so that the \
         next build runs every task that read it\n",
        saved.display()
    );
    let (_, after) = log(&res)
        .split_once("second ok")
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .unwrap();
    assert!(after.contains(&said), "{}", log(&res));
    let planted = env.derived_data.parent().unwrap().join("fake-planted");
    let modified = |f: &Path| fs::metadata(f).unwrap().modified().unwrap();
    assert!(
        modified(&saved) > modified(&planted),
        "the time as the save left it"
    );
    assert_eq!(
        fs::read_to_string(&saved).unwrap(),
        PLANTED,
        "the bytes kept"
    );
}

/// A file listed before the build (`draftvm-read-changed`), changed during the first run
/// (the agent's save) and put back during the second run to the bytes it held before the first, changed while the
/// second run ran: that run's scan may have read the first run's bytes, as `after_the_second` says of any save.
#[tokio::test]
async fn a_file_put_back_during_the_second_run_to_its_bytes_before_the_first_is_asked() {
    let w = World::new("passed-second-undo").await;
    let r = &w.r;
    let env = r.env(true);
    let undone = w.header("Undone.h", PLANTED);
    read(&env, &[&undone]);
    fs::write(env.derived_data.join(LIST), "Undone.h\n").unwrap();
    r.plan(
        &env,
        &[
            "0 wait first ok",
            &plant(&undone, "second ok"),
            "0 now never",
        ],
    );
    let dir = env.derived_data.parent().unwrap().to_path_buf();
    let edit = undone.clone();
    let agent = std::thread::spawn(move || {
        let started = dir.join("fake-started");
        for _ in 0..1200 {
            if started.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        fs::write(&edit, "the agent's edit\n").unwrap();
        fs::write(dir.join("fake-go"), b"").unwrap();
    });
    let res = w.build(&env).await;
    agent.join().unwrap();
    assert!(res.ok, "{}", log(&res));
    assert_eq!(res.retried.as_ref(), Some(&undone), "{}", log(&res));
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    assert_eq!(fs::read_to_string(&undone).unwrap(), PLANTED, "put back");
    let said = format!(
        "draftvm: {} changed while this cached build ran once more",
        undone.display()
    );
    assert!(
        log(&res).contains(&said),
        "not asked after the second run:\n{}",
        log(&res)
    );
}

/// A file the first run changed (listed after it) that the second run writes again with the bytes it held at that
/// run's start, as a dependency's script phase writes its generated header on every build, is no change: the list's
/// files are hashed at the second run's start, so nothing is said and no time moves for it; before, its readers ran
/// once more in the next build.
#[tokio::test]
async fn a_file_written_again_with_its_bytes_during_the_second_run_is_not_asked() {
    let w = World::new("passed-second-same").await;
    let r = &w.r;
    let env = r.env(true);
    let gen = w.header("Gen.h", "a");
    read(&env, &[&gen]);
    r.plan(
        &env,
        &[
            &plant(&gen, "first ok"),
            &plant(&gen, "second ok"),
            "0 now never",
        ],
    );
    let res = w.build(&env).await;
    assert!(res.ok, "{}", log(&res));
    assert_eq!(res.retried.as_ref(), Some(&gen));
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    assert!(
        !log(&res).contains("changed while this cached build ran once more"),
        "{}",
        log(&res)
    );
    assert_eq!(fs::read_to_string(&gen).unwrap(), PLANTED);
}

/// The same after a second run that fails on its code, not on the cache (`recover.rs` asks after the second run passing
/// or failing): what changed while it ran has its time moved, and no third run follows.
#[tokio::test]
async fn a_file_changed_during_a_failing_second_run_has_its_time_moved_after_it() {
    let w = World::new("passed-second-fails").await;
    let r = &w.r;
    let env = r.env(true);
    let gen = w.header("Gen.h", "a");
    let saved = w.header("Saved.h", "b");
    read(&env, &[&gen, &saved]);
    r.plan(
        &env,
        &[
            &plant(&gen, "first ok"),
            &error_planting(&saved),
            "0 now never",
        ],
    );
    let res = w.build(&env).await;
    assert!(!res.ok, "{}", log(&res));
    assert_eq!(r.calls(&env).len(), 2, "{}", log(&res));
    let said = format!(
        "draftvm: {} changed while this cached build ran once more",
        saved.display()
    );
    assert!(log(&res).contains(&said), "{}", log(&res));
}
