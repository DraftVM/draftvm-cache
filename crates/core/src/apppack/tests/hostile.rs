//! A store a broken or hostile host hands the lookup: a blob
//! that is a link out of the store, a FIFO where a blob, a record or a learned input should be, a folder in the
//! store's folders. Each is a miss or an error at once, never a hang and never a hit on bytes no lookup checked.

use super::tamper::*;
use super::*;
use crate::apppack::store::{Store, BLOBS, KEYS};
use crate::tests::sys::mkfifo;
use std::time::Duration;

/// Row 6 and invariant "a hit installs only bytes whose hash was checked": a blob that is a symlink to a file
/// outside the store (here the kept tree's own product file, as a store that linked instead of cloning would hold)
/// is hashed through the link at lookup and copied through it at materialise. A write to that file between the two
/// puts unchecked bytes into the bundle.
#[test]
fn a_blob_that_is_a_symlink_out_of_the_store_never_puts_unchecked_bytes_in_a_bundle() {
    let rig = Rig::new("h6-symlink");
    rig.build();
    let app = blob_of(&rig, "binary 1");
    fs::remove_file(&app).expect("rm");
    std::os::unix::fs::symlink(rig.app.join("App"), &app).expect("a link out of the store");
    let pack = match rig.packs.decide(&rig.req()) {
        Decision::Hit { pack } => pack,
        // Refusing the link is the safe answer.
        _ => return,
    };
    // The next build of the kept tree rewrites its product in place.
    fs::write(rig.app.join("App"), "binary 2").expect("rewrite");
    let into = rig.root.join("out");
    fs::create_dir_all(&into).expect("the folder");
    let bundle = rig.packs.materialize(&pack, &into).expect("materialised");
    let got = fs::read(bundle.join("App")).expect("the App");
    assert_eq!(
        hex(&got),
        hex(b"binary 1"),
        "the bundle holds bytes no lookup checked: {:?}",
        String::from_utf8_lossy(&got)
    );
}

/// Row 6, liveness: a blob that is a FIFO must not hang the lookup (and the build holding the key's flight with it).
#[test]
fn a_blob_that_is_a_fifo_does_not_hang_the_lookup() {
    let rig = Rig::new("h6-fifo-blob");
    rig.build();
    let app = blob_of(&rig, "binary 1");
    fs::remove_file(&app).expect("rm");
    mkfifo(&app);
    let done = lookup_in_thread(&rig);
    let answered = done.recv_timeout(Duration::from_secs(5)).ok();
    // Free the thread either way, so nothing of this test is left blocked.
    let after = answered
        .clone()
        .or_else(|| unblock(&app, &done, Duration::from_secs(20)));
    assert!(
        answered.is_some(),
        "the lookup was still blocked in open(2) on the FIFO after 5 s (it answered {after:?} once unblocked)"
    );
}

/// Row 6, liveness: a FIFO under `keys/` (any name) must not hang a miss, whose scan opens every record's head.
#[test]
fn a_record_that_is_a_fifo_does_not_hang_a_miss() {
    let rig = Rig::new("h6-fifo-key");
    rig.build();
    rig.repo.write("ios/Podfile", "pod 2"); // a miss: the scan of every head runs
    let fifo = rig.packs.dir().join(KEYS).join("e".repeat(64));
    mkfifo(&fifo);
    let done = lookup_in_thread(&rig);
    let answered = done.recv_timeout(Duration::from_secs(5)).ok();
    let after = answered
        .clone()
        .or_else(|| unblock(&fifo, &done, Duration::from_secs(20)));
    let _ = fs::remove_file(&fifo);
    assert!(
        answered.is_some(),
        "every miss on this Mac hangs on one FIFO under keys/ (it answered {after:?} once unblocked)"
    );
}

/// A learned input replaced by a FIFO: the lookup that hashes it answers at once (a changed input, a miss) instead
/// of hanging in open(2) with the key's flight held.
#[test]
fn a_learned_input_that_is_a_fifo_does_not_hang_the_lookup() {
    let rig = Rig::new("h6-fifo-learned");
    // A file outside the checkout the build read, which no listing of the checkout asks.
    let input = rig.root.parent().unwrap().join("tools/build.cfg");
    fs::create_dir_all(input.parent().unwrap()).expect("the folder");
    fs::write(&input, "flags: 1\n").expect("the input");
    build_db(&rig.derived, &[format!("N{}", input.display())]);
    rig.build();
    fs::remove_file(&input).expect("rm");
    mkfifo(&input);
    let done = lookup_in_thread(&rig);
    let answered = done.recv_timeout(Duration::from_secs(5)).ok();
    let after = answered
        .clone()
        .or_else(|| unblock(&input, &done, Duration::from_secs(20)));
    let _ = fs::remove_file(&input);
    assert!(
        answered.is_some(),
        "the lookup was still blocked on the learned input's FIFO after 5 s (it answered {after:?} once unblocked)"
    );
}

/// The same through a link: a learned input is read through its links, so a link whose target becomes a FIFO after
/// the record must still not hang the lookup.
#[test]
fn a_learned_input_whose_link_leads_to_a_fifo_does_not_hang_the_lookup() {
    let rig = Rig::new("h6-fifo-learned-link");
    let tools = rig.root.parent().unwrap().join("tools");
    fs::create_dir_all(&tools).expect("the folder");
    let input = tools.join("build.cfg");
    fs::write(&input, "flags: 1\n").expect("the input");
    let link = tools.join("link.cfg");
    std::os::unix::fs::symlink("build.cfg", &link).expect("the link");
    build_db(&rig.derived, &[format!("N{}", link.display())]);
    rig.build();
    fs::remove_file(&input).expect("rm");
    mkfifo(&input);
    let done = lookup_in_thread(&rig);
    let answered = done.recv_timeout(Duration::from_secs(5)).ok();
    let after = answered
        .clone()
        .or_else(|| unblock(&input, &done, Duration::from_secs(20)));
    let _ = fs::remove_file(&input);
    assert!(
        answered.is_some(),
        "the lookup was still blocked on the FIFO behind the learned input's link after 5 s (it answered {after:?} once unblocked)"
    );
}

/// A blob rewritten in place between the lookup that hashed it and the materialise (same length, other bytes): the
/// bundle's copy is hashed as it lands, so the materialise fails and leaves no bundle, never unchecked bytes.
#[test]
fn a_blob_rewritten_after_the_lookup_never_reaches_a_bundle() {
    let rig = Rig::new("h6-rewritten");
    rig.build();
    let pack = rig.hit();
    let app = blob_of(&rig, "binary 1");
    fs::set_permissions(&app, fs::Permissions::from_mode(0o644)).expect("chmod");
    fs::write(&app, "binary 2").expect("rewritten in place");
    let into = rig.root.join("out");
    fs::create_dir_all(&into).expect("the folder");
    let made = rig.packs.materialize(&pack, &into);
    assert!(made.is_err(), "{made:?}");
    assert!(!into.join("App.app").exists(), "a partial bundle was left");
}

/// Rows 6 and 7 (unbounded growth): the reaper takes what nobody names, one entry at a time. A folder under
/// `blobs/` that no record names (a blob turned into a folder, then the product changed so nothing lands it again)
/// or under `keys/` must not stop it: else nothing is ever evicted again and the store grows without bound.
#[test]
fn a_folder_in_blobs_or_keys_never_stops_the_reaper() {
    let mut stopped = Vec::new();
    for under in [BLOBS, KEYS] {
        let rig = Rig::new(&format!("h67-reap-{under}"));
        rig.build();
        let stray = rig.packs.dir().join(under).join("f".repeat(64));
        fs::create_dir_all(stray.join("x")).expect("a folder");
        let later = SystemTime::now() + 2 * GRACE;
        if let Err(e) = rig.packs.store.reap(0, later, GRACE) {
            // What it would have evicted is still there.
            let left = names(&rig.packs.dir().join(KEYS)).len();
            stopped.push(format!("{under}/: {e} ({left} entries left in keys/)"));
        }
        // The folder itself goes, with what it holds: no record names it and it is old.
        if stray.exists() {
            stopped.push(format!("{under}/: the folder stayed"));
        }
    }
    assert!(
        stopped.is_empty(),
        "a folder stops every reap from now on, so the store is never evicted again: {stopped:?}"
    );
}

/// Row 6, "huge counts": the reaper sums the lengths a record states before any blob is read. A rehashed record
/// stating two huge lengths must not panic the reaper (a debug build's overflow check) nor wrap the bound (release).
#[test]
fn a_record_stating_huge_lengths_never_panics_or_wraps_the_reaper() {
    let rig = Rig::new("h6-huge");
    let key = rig.build();
    let path = record_path(&rig, &key);
    let (head, body) = lines(&path);
    let mut v: serde_json::Value = serde_json::from_str(&body).expect("json");
    for e in v["entries"].as_array_mut().expect("entries") {
        if e["kind"] == "file" {
            e["bytes"] = serde_json::json!(u64::MAX / 2 + 1);
        }
    }
    fs::write(&path, rehash(&head, &v.to_string())).expect("plant");
    let old = SystemTime::now() - 2 * GRACE;
    set_modified(&path, old);
    let store = Store::open(rig.packs.dir().to_path_buf()).expect("the store");
    let reaped = std::panic::catch_unwind(|| store.reap(1 << 30, SystemTime::now(), GRACE));
    assert!(
        reaped.is_ok(),
        "a record stating huge lengths panics every reaper that scans it"
    );
    let reaped = reaped.expect("no panic").expect("reaped");
    assert_eq!(
        reaped.keys, 1,
        "a record stating far more than the bound was kept: {reaped:?}"
    );
}

/// Row 12 and invariant "no state outside the store's own trust is trusted": a store any local user can write
/// (folders 0777) is opened and served from as if this user wrote it, though the record's hash proves only that it
/// is whole. The safe answer is to refuse it (`off`), as the build cache's kept trees refuse a stranger's.
#[test]
fn a_store_others_can_write_is_not_trusted() {
    let rig = Rig::new("h12-world");
    rig.build();
    for dir in ["", KEYS, BLOBS, "tmp"] {
        fs::set_permissions(rig.packs.dir().join(dir), fs::Permissions::from_mode(0o777))
            .expect("chmod");
    }
    let opened = AppPacks::open(&rig.root);
    assert!(
        opened.is_err(),
        "a store others can write is opened and its packs served"
    );
}

/// Row 7: the store's folder replaced by a link: its records and blobs are then outside the cache root, which
/// nothing checks. The safe answer is to refuse a store that is a link.
#[test]
fn a_store_that_is_a_link_is_not_followed() {
    let rig = Rig::new("h7-link");
    let elsewhere = rig.root.parent().expect("top").join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("the folder");
    fs::remove_dir_all(rig.root.join("apps")).expect("rm apps");
    std::os::unix::fs::symlink(&elsewhere, rig.root.join("apps")).expect("apps -> elsewhere");
    let opened = AppPacks::open(&rig.root);
    assert!(
        opened.is_err(),
        "the store was opened through a link to {}",
        elsewhere.display()
    );
}

/// A record of a format this binary does not know is never served, and an older binary's reaper leaves it to the
/// binary that wrote it: else two versions of the tool on one cache root delete each
/// other's packs every ten minutes. A newer binary keeps its store in its
/// own layout's folder, `apps/v2/` beside this one's `apps/v1/`, which this binary neither reads nor reaps; the
/// record is planted there, with a blob of its own.
#[test]
fn a_record_of_a_newer_format_is_never_served_and_never_reaped_as_torn() {
    let rig = Rig::new("h5-format");
    let key = rig.build();
    let (head, body) = lines(&record_path(&rig, &key));
    // The newer binary's key for the same inputs is another name (its version string moves the hash).
    let newer_key = hex(b"draftvm-app-pack-v3 ...");
    let newer_head = head
        .replace(key.as_str(), &newer_key)
        .replacen("{", "{\"format\":3,", 1);
    let newer_store = rig.root.join("apps/v2");
    fs::create_dir_all(newer_store.join(KEYS)).expect("the newer store");
    fs::create_dir_all(newer_store.join(BLOBS)).expect("its blobs");
    let newer = newer_store.join(KEYS).join(&newer_key);
    fs::write(&newer, rehash(&newer_head, &body)).expect("the newer record");
    let newer_blob = newer_store.join(BLOBS).join(hex(b"newer"));
    fs::write(&newer_blob, "newer").expect("its blob");
    set_modified(&newer_blob, SystemTime::now() - 2 * GRACE);
    assert!(rig.is_hit(), "this binary's own pack still serves");
    set_modified(&newer, SystemTime::now() - 2 * GRACE);
    rig.packs
        .store
        .reap(u64::MAX, SystemTime::now(), GRACE)
        .expect("reaped");
    assert!(
        newer.exists() && newer_blob.exists(),
        "an older binary's reaper deleted a newer binary's record or blob"
    );
}

/// The layout before versions (`apps/keys`, `apps/blobs`, `apps/tmp`), which no binary of a layout reads, is removed
/// by the reaper: a one-time miss for a store of today's dev binaries, then the pack of this layout.
#[test]
fn the_layout_before_versions_is_removed_by_the_reaper() {
    let rig = Rig::new("h5-old-layout");
    for old in ["keys", "blobs", "tmp"] {
        fs::create_dir_all(rig.root.join("apps").join(old).join("x")).expect("the old folder");
    }
    rig.build();
    rig.packs.reap(u64::MAX).expect("reaped");
    for old in ["keys", "blobs", "tmp"] {
        assert!(!rig.root.join("apps").join(old).exists(), "{old}");
    }
    assert!(rig.is_hit());
}
