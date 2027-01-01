//! The tests' temp sweep (`tests::temp`): a gone process's folder, a stale folder of this pid, the budget.

use super::*;

/// A test that fails between making a folder read-only and restoring it (the "refuses" cases; a mutant does it on
/// purpose) leaves a folder `remove_dir_all` cannot empty: the sweep makes it writable and deletes it anyway.
#[test]
fn the_sweep_deletes_a_gone_process_folder_even_with_a_read_only_folder_in_it() {
    use std::os::unix::fs::PermissionsExt;
    let top = scratch("sweep-top");
    let mut child = crate::one_spawn::spawn(&mut std::process::Command::new("true")).unwrap();
    let pid = child.id();
    child.wait().unwrap(); // gone, and reaped: kill(pid, 0) answers ESRCH
    let ro = top.join(pid.to_string()).join("refuse/readonly");
    fs::create_dir_all(&ro).unwrap();
    fs::write(ro.join("entry"), b"").unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o500)).unwrap();
    let mine = top.join(std::process::id().to_string());
    fs::create_dir_all(&mine).unwrap();
    sweep_gone(&top, usize::MAX);
    assert!(
        !top.join(pid.to_string()).exists(),
        "the gone process's folder is left"
    );
    assert!(mine.exists(), "a live process's folder is kept");
}

/// A folder this process's pid has already, an earlier process's of the same pid, is set aside before the first test
/// gets its path, and the sweep deletes it, so a test never meets an old run's files: 14 app pack tests failed on
/// "the link: File exists" (`apppack/testrepo.rs`) beside a stale `<temp>/dvt/<pid>`.
#[test]
fn a_stale_folder_of_this_pid_is_set_aside_and_swept() {
    let top = scratch("stale-top");
    let stale = top.join("4242/testrepo/link");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("file"), b"an old run's").unwrap();
    set_aside(&top, 4242);
    assert!(
        !top.join("4242").exists(),
        "the stale folder is still in the way"
    );
    let aside = fs::read_dir(&top).unwrap().flatten().map(|e| e.file_name());
    let names: Vec<String> = aside.map(|n| n.to_string_lossy().into_owned()).collect();
    assert!(
        names.len() == 1 && names[0].starts_with(".gone.4242."),
        "{names:?}"
    );
    set_aside(&top, 4242); // none there now: nothing moves, nothing fails
    sweep_gone(&top, usize::MAX);
    assert_eq!(
        fs::read_dir(&top).unwrap().count(),
        0,
        "the set-aside folder is left"
    );
}

/// A test process that died once left millions of files under its folder, and the sweep that emptied it at the first
/// test's start held every core test for minutes: one sweep deletes at most its budget, and the next takes the rest.
#[test]
fn a_sweep_deletes_at_most_its_budget_and_the_next_takes_the_rest() {
    let top = scratch("sweep-budget");
    let mut child = crate::one_spawn::spawn(&mut std::process::Command::new("true")).unwrap();
    let pid = child.id();
    child.wait().unwrap(); // gone, and reaped: kill(pid, 0) answers ESRCH
    let files = top.join(pid.to_string()).join("left/files");
    fs::create_dir_all(&files).unwrap();
    for i in 0..30 {
        fs::write(files.join(i.to_string()), b"").unwrap();
    }
    sweep_gone(&top, 10);
    assert_eq!(
        fs::read_dir(&files).unwrap().count(),
        20,
        "a sweep with a budget of 10 deleted another number of files"
    );
    sweep_gone(&top, 100);
    assert!(
        !top.join(pid.to_string()).exists(),
        "the next sweep left the rest"
    );
}

/// A test process that ends, after a pass or after a panicked test (a failed assertion is one: libtest ends the process
/// by `exit` either way), takes its own `<temp>/dvt/<pid>` folder with it, a read-only folder in it too: 4,328 folders
/// and 19.5 GB of one laptop's temp folder were the ones no process cleaned. The child writes where its folder
/// is to `WHERE`; a process that is killed leaves its folder to the next sweep.
#[test]
fn a_test_process_removes_its_own_folder_when_it_ends() {
    use std::os::unix::fs::PermissionsExt;
    const CHILD: &str = "DVT_OWN_FOLDER_CHILD";
    const WHERE: &str = "DVT_OWN_FOLDER_WHERE";
    if let Some(how) = std::env::var_os(CHILD) {
        let ro = temp("own-folder/closed/in");
        fs::create_dir_all(&ro).unwrap();
        fs::write(ro.join("file"), b"x").unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o0)).unwrap();
        let said = std::env::var_os(WHERE).unwrap();
        fs::write(said, temp("").as_os_str().as_encoded_bytes()).unwrap();
        assert!(how != "panic", "the child's test fails on purpose");
        return;
    }
    for how in ["pass", "panic"] {
        let said = scratch(&format!("own-folder-said-{how}")).join("where");
        let mut child = crate::one_spawn::spawn(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::sweep::a_test_process_removes_its_own_folder_when_it_ends",
                ])
                .env(CHILD, how)
                .env(WHERE, &said)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        )
        .unwrap();
        assert_eq!(child.wait().unwrap().success(), how == "pass");
        let folder = PathBuf::from(fs::read_to_string(&said).unwrap());
        assert!(
            !folder.exists(),
            "the process that ended by {how} left {}",
            folder.display()
        );
    }
}
