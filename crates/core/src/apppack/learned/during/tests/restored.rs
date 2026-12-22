//! The restore question before a build: what the last build read that changed since it began with an older time, less
//! what its record shows unchanged; and its counts on a real kept tree, by hand.

use super::*;
use crate::apppack::testrepo::{existing_input, record};

/// Before a build, the files the last build read that changed after it ended with their modification time left older
/// than that end: a header restored or copied with `cp -p` to another version, other bytes at an older time, a mode
/// changed after it, which no time tells from a restore, and a link made after it to an older file; not a file edited
/// since (its time is new, so the driver and clang see it), one unchanged, nor a build's own output. The last build's
/// end is its database's time; change times cannot be set, so the order is real: the files made, then the database,
/// then the changes.
#[test]
fn the_files_the_last_build_read_and_that_changed_since_with_an_older_time_are_named() {
    let (ws, cache, derived) = world("ln-restored");
    let restored = file(&ws.join("ios/App/Kit.h"), "#define K 1\n");
    let moded = file(&ws.join("ios/App/Mode.h"), "#define M 1\n");
    let edited = file(&ws.join("ios/App/Edited.h"), "#define E 1\n");
    let unchanged = file(&ws.join("ios/App/Same.h"), "#define S 1\n");
    let output = file(
        &derived.join("Build/Products/Debug-iphonesimulator/o.h"),
        "o",
    );
    // the link's target old in both its times, so only the link made after the build names it
    let older = file(&ws.join("ios/Pods/Kit/Older.h"), "#define O 1\n");
    set_modified(&older, SystemTime::now() - HOUR);
    let link = ws.join("ios/Pods/Headers/Kit.h");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let ended = SystemTime::now();
    database(
        &derived,
        &[&restored, &moded, &edited, &unchanged, &output, &link],
        ended,
    );
    std::thread::sleep(Duration::from_millis(50));
    let an_hour_before = ended - HOUR;
    fs::write(&restored, "#define K 2\n").unwrap();
    set_modified(&restored, an_hour_before);
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&moded, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&edited, "#define E 2\n").unwrap();
    fs::write(&output, "p").unwrap();
    set_modified(&output, an_hour_before);
    std::os::unix::fs::symlink(&older, &link).unwrap();
    let r = roots(&ws, &cache, &derived);
    // A database with no records (only `key_names`, as `build_db` makes it): every file the rule names is unrecorded.
    let found = Restored {
        files: vec![restored, moded, link],
        same: 0,
        unrecorded: 3,
    };
    assert_eq!(restored_since_last(&r, None), Ok(found));
}

/// No last build, no file to ask: a kept tree's first build has no database, and nothing it read can be stale against
/// a build that never ran; a database past the bound is no answer, as the question after a build says.
#[test]
fn a_kept_tree_with_no_database_names_nothing_and_one_past_the_bound_is_no_answer() {
    let (ws, cache, derived) = world("ln-restored-none");
    let r = roots(&ws, &cache, &derived);
    assert_eq!(restored_since_last(&r, None), Ok(Restored::default()));
    let (a, b) = (file(&ws.join("a.h"), "a"), file(&ws.join("b.h"), "b"));
    database(&derived, &[&a, &b], SystemTime::now());
    assert!(restored_within(&r, None, 1)
        .unwrap_err()
        .contains("more than 1 files"));
}

/// Of the files the change-time rule names, those still what the last build's database records, by size and time (a
/// mode changed, a link remade to the same file, as `pod install` remakes CocoaPods' header links), are left out and
/// counted; one restored at its size with an older time, which its record no longer holds, is named; one with no
/// record is named and counted as unrecorded.
#[test]
fn a_named_file_still_as_recorded_is_left_out_and_one_with_no_record_is_named_and_counted() {
    let (ws, cache, derived) = world("ln-restored-records");
    let restored = file(&ws.join("ios/App/Kit.h"), "#define K 1\n");
    let moded = file(&ws.join("ios/App/Mode.h"), "#define M 1\n");
    let unrecorded = file(&ws.join("ios/App/No.h"), "#define N 1\n");
    let real = file(&ws.join("ios/Pods/Kit/Real.h"), "#define R 1\n");
    let link = ws.join("ios/Pods/Headers/Real.h");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    for f in [&restored, &moded, &unrecorded, &real] {
        set_modified(f, SystemTime::now() - HOUR);
    }
    std::thread::sleep(Duration::from_millis(50));
    let ended = SystemTime::now();
    database(&derived, &[&restored, &moded, &unrecorded, &link], ended);
    for f in [&restored, &moded, &link] {
        let value = existing_input(&fs::metadata(f).unwrap());
        record(&derived, &format!("N{}", f.display()), &value);
    }
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&restored, "#define K 2\n").unwrap();
    set_modified(&restored, ended - HOUR / 2);
    use std::os::unix::fs::PermissionsExt;
    for f in [&moded, &unrecorded] {
        fs::set_permissions(f, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let r = roots(&ws, &cache, &derived);
    let found = Restored {
        files: vec![restored, unrecorded],
        same: 2,
        unrecorded: 1,
    };
    assert_eq!(restored_since_last(&r, None), Ok(found));
}

/// A header replaced at its size by other bytes carrying the same whole-second time as the one the last build read (two
/// versions from archives with fixed times) is named and counted as unrecorded: its record matches it, but a whole
/// second tells no two versions apart, so the change-time rule decides.
#[test]
fn a_restore_at_the_same_whole_second_time_is_named_though_its_record_matches() {
    let (ws, cache, derived) = world("ln-restored-whole-second");
    let header = file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n");
    let fixed = std::time::UNIX_EPOCH + Duration::from_secs(315_532_800);
    set_modified(&header, fixed);
    std::thread::sleep(Duration::from_millis(50));
    let ended = SystemTime::now();
    database(&derived, &[&header], ended);
    let value = existing_input(&fs::metadata(&header).unwrap());
    record(&derived, &format!("N{}", header.display()), &value);
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&header, "#define K 2\n").unwrap();
    set_modified(&header, fixed);
    let r = roots(&ws, &cache, &derived);
    let found = Restored {
        files: vec![header],
        same: 0,
        unrecorded: 1,
    };
    assert_eq!(restored_since_last(&r, None), Ok(found));
}

/// A restore that landed inside the last build's window, after its start and before the database's last write, is
/// named even when llbuild's record matches it: llbuild may have recorded the restored file after the Swift driver
/// had already skipped its compile (an uncached build has no question of its own), so the record proves nothing of
/// what that build compiled; it is counted with the files no record covers.
#[test]
fn a_restore_inside_the_last_builds_window_is_named_though_llbuild_recorded_it() {
    let (ws, cache, derived) = world("ln-restored-window");
    let header = file(&ws.join("ios/App/Kit.h"), "#define K 1\n");
    set_modified(&header, SystemTime::now() - 2 * HOUR);
    std::thread::sleep(Duration::from_millis(50));
    let started = SystemTime::now();
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&header, "#define K 22\n").unwrap();
    set_modified(&header, started - HOUR + Duration::from_nanos(123_457));
    std::thread::sleep(Duration::from_millis(50));
    database(&derived, &[&header], SystemTime::now());
    let value = existing_input(&fs::metadata(&header).unwrap());
    record(&derived, &format!("N{}", header.display()), &value);
    let r = roots(&ws, &cache, &derived);
    let found = Restored {
        files: vec![header],
        same: 0,
        unrecorded: 1,
    };
    assert_eq!(restored_since_last(&r, Some(started)), Ok(found));
}

/// A link the last build read whose target was put back with an older time is named by the link, though the link
/// itself was not remade (a CocoaPods header link to a pod header restored with `cp -p`); a link remade to a target
/// edited since, with a new time, is not, since the driver sees that time.
#[test]
fn a_links_restored_target_is_named_and_a_newer_one_is_not() {
    let (ws, cache, derived) = world("ln-restored-link-target");
    let real = file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n");
    let newer = file(&ws.join("ios/Pods/Kit/New.h"), "#define N 1\n");
    set_modified(&real, SystemTime::now() - 2 * HOUR);
    let (link, link2) = (
        ws.join("ios/Pods/Headers/Kit.h"),
        ws.join("ios/Pods/Headers/New.h"),
    );
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    std::os::unix::fs::symlink(&newer, &link2).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let ended = SystemTime::now();
    database(&derived, &[&link, &link2], ended);
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&real, "#define K 2\n").unwrap();
    set_modified(&real, ended - HOUR);
    fs::write(&newer, "#define N 2\n").unwrap();
    fs::remove_file(&link2).unwrap();
    std::os::unix::fs::symlink(&newer, &link2).unwrap();
    let r = roots(&ws, &cache, &derived);
    let found = Restored {
        files: vec![link],
        same: 0,
        unrecorded: 1,
    };
    assert_eq!(restored_since_last(&r, None), Ok(found));
}

/// The window is asked of both names on a link's way: a link whose target was put back inside the last build's window,
/// and a link remade inside it to an older file, are named though their records (llbuild's, of the target as it read
/// it after the change) match them now.
#[test]
fn a_links_target_restored_or_the_link_remade_inside_the_window_is_named() {
    let (ws, cache, derived) = world("ln-restored-window-links");
    let (kit, old) = (
        file(&ws.join("ios/Pods/Kit/Kit.h"), "#define K 1\n"),
        file(&ws.join("ios/Pods/Kit/Old.h"), "#define O 1\n"),
    );
    let new = file(&ws.join("ios/Pods/Kit/New.h"), "#define N 1\n");
    for f in [&kit, &old, &new] {
        set_modified(f, SystemTime::now() - 2 * HOUR);
    }
    let (to_kit, to_new) = (
        ws.join("ios/Pods/Headers/Kit.h"),
        ws.join("ios/Pods/Headers/Swap.h"),
    );
    fs::create_dir_all(to_kit.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&kit, &to_kit).unwrap();
    std::os::unix::fs::symlink(&new, &to_new).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let started = SystemTime::now();
    std::thread::sleep(Duration::from_millis(50));
    fs::write(&kit, "#define K 22\n").unwrap();
    set_modified(&kit, started - HOUR + Duration::from_nanos(123_457));
    fs::remove_file(&to_new).unwrap();
    std::os::unix::fs::symlink(&old, &to_new).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    database(&derived, &[&to_kit, &to_new], SystemTime::now());
    for link in [&to_kit, &to_new] {
        let value = existing_input(&fs::metadata(link).unwrap());
        record(&derived, &format!("N{}", link.display()), &value);
    }
    let r = roots(&ws, &cache, &derived);
    let found = Restored {
        files: vec![to_kit, to_new],
        same: 0,
        unrecorded: 2,
    };
    assert_eq!(restored_since_last(&r, Some(started)), Ok(found));
}

/// By hand, on a real kept tree: `DRAFTVM_RESTORE_TREE=<kept tree> DRAFTVM_RESTORE_CHECKOUT=<checkout>
/// DRAFTVM_RESTORE_OUT=<folder> DEVELOPER_DIR=<its Xcode> cargo test --release
/// count_the_restore_question_on_a_kept_tree -- --ignored --nocapture` asks the restore question as the runner would
/// before the next build (its start mark the tree's `draftvm-started`) and prints what the change-time rule names,
/// what the record leaves of it, and the time each took; it writes the files read, those the rule names and those
/// left after the record to `read.txt`, `rule.txt` and `files.txt` in the folder, one path a line. Reads only.
#[test]
#[ignore = "a real kept tree's counts, run by hand"]
fn count_the_restore_question_on_a_kept_tree() {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(derived), Some(ws), Some(out)) = (
        var("DRAFTVM_RESTORE_TREE"),
        var("DRAFTVM_RESTORE_CHECKOUT"),
        var("DRAFTVM_RESTORE_OUT"),
    ) else {
        eprintln!("DRAFTVM_RESTORE_TREE, _CHECKOUT or _OUT unset: nothing counted");
        return;
    };
    let derived = derived.canonicalize().unwrap();
    let ws = ws.canonicalize().unwrap();
    let cache = derived.ancestors().nth(4).unwrap().to_path_buf();
    let dev =
        var("DEVELOPER_DIR").unwrap_or_else(|| "/Applications/Xcode.app/Contents/Developer".into());
    let r = Roots {
        workspace: &ws,
        cache_root: &cache,
        derived_data: &derived,
        developer_dir: &dev,
    };
    // the runner's mark, `build/changed/restore.rs`' `STARTED`, which this by-hand tool cannot reach from here
    let since = fs::metadata(derived.join("draftvm-started"))
        .and_then(|m| m.modified())
        .ok();
    let db = derived.join(BUILD_DB);
    // with no mark, the database's time, as the question takes it
    let boundary = since.unwrap_or_else(|| fs::metadata(&db).and_then(|m| m.modified()).unwrap());
    let t = Instant::now();
    let read = super::super::read(&db, &r, ROWS_MAX).unwrap();
    let rule = asked(&read, |f| restored(f, boundary)).unwrap();
    let rule_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let found = restored_since_last(&r, since).unwrap();
    let whole_ms = t.elapsed().as_secs_f64() * 1000.0;
    let lines = |files: &[PathBuf]| -> String {
        files.iter().map(|f| format!("{}\n", f.display())).collect()
    };
    let read_paths: Vec<PathBuf> = read.iter().map(PathBuf::from).collect();
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("read.txt"), lines(&read_paths)).unwrap();
    fs::write(out.join("rule.txt"), lines(&rule)).unwrap();
    fs::write(out.join("files.txt"), lines(&found.files)).unwrap();
    println!(
        "read {} rule {} files {} same {} unrecorded {} rule_ms {rule_ms:.1} whole_ms {whole_ms:.1}",
        read.len(),
        rule.len(),
        found.files.len(),
        found.same,
        found.unrecorded
    );
}
