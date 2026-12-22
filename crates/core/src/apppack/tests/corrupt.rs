//! A stored pack's files changed under it: a blob swapped, unreadable, a
//! folder or gone; a record gone, cut, rehashed after a hand edit or reordered; a crafted record that would write
//! outside its bundle. Each is a miss or no record, never a hit on other bytes, and the next record converges.

use super::tamper::*;
use super::*;
use crate::apppack::store::{Record, BLOBS};

/// Row 6: a blob replaced by another blob's bytes (same length or not) fails its hash: a miss, and the next record
/// converges.
#[test]
fn a_blob_replaced_by_another_blobs_bytes_is_a_miss() {
    let rig = Rig::new("h6-swap");
    let key = rig.build();
    let app = blob_of(&rig, "binary 1");
    let x = fs::read(blob_of(&rig, "x")).expect("the x blob");
    fs::set_permissions(&app, fs::Permissions::from_mode(0o644)).expect("chmod");
    fs::write(&app, x).expect("swap");
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    assert_eq!(rig.build(), key);
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// Row 6: a blob made unreadable (mode 000) is a miss, dropped, and the next record lands it again.
#[test]
fn a_blob_made_unreadable_is_a_miss_and_the_next_record_converges() {
    let rig = Rig::new("h6-mode000");
    let key = rig.build();
    let app = blob_of(&rig, "binary 1");
    fs::set_permissions(&app, fs::Permissions::from_mode(0o000)).expect("chmod");
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    assert_eq!(rig.build(), key);
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// Row 6: a blob turned into a folder is a miss; the next record replaces the folder with the blob.
#[test]
fn a_blob_turned_into_a_folder_is_a_miss_and_the_next_record_converges() {
    let rig = Rig::new("h6-folder");
    let key = rig.build();
    let app = blob_of(&rig, "binary 1");
    fs::remove_file(&app).expect("rm");
    fs::create_dir_all(app.join("inside")).expect("a folder");
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    assert_eq!(rig.build(), key);
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// Row 6: every blob deleted is a miss naming one, and the next record converges.
#[test]
fn all_blobs_deleted_is_a_miss_and_the_next_record_converges() {
    let rig = Rig::new("h6-all-blobs");
    let key = rig.build();
    for blob in crate::store::entries(&rig.packs.dir().join(BLOBS)).expect("blobs") {
        fs::remove_file(blob).expect("rm");
    }
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    assert_eq!(rig.build(), key);
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// Row 6: the record deleted, its blobs kept: a plain miss, and once old they are the reaper's.
#[test]
fn a_record_deleted_with_its_blobs_kept_is_a_miss_and_its_blobs_are_reaped() {
    let rig = Rig::new("h6-record-gone");
    let key = rig.build();
    fs::remove_file(record_path(&rig, &key)).expect("rm");
    assert_eq!(rig.missed().1, Miss::NoPack);
    let later = SystemTime::now() + 2 * GRACE;
    let reaped = rig
        .packs
        .store
        .reap(u64::MAX, later, GRACE)
        .expect("reaped");
    assert_eq!(reaped.blobs, 5, "{reaped:?}"); // 3 product files, the input list, the installed list
    assert!(names(&rig.packs.dir().join(BLOBS)).is_empty());
}

/// Row 6: a record cut at every byte is no record, and never a hit.
#[test]
fn every_prefix_of_a_record_is_no_record() {
    let rig = Rig::new("h6-prefix");
    let key = rig.build();
    let whole = fs::read(record_path(&rig, &key)).expect("the record");
    for n in 0..whole.len() {
        assert!(
            Record::parse(&whole[..n], key.as_str()).is_none(),
            "the first {n} of {} bytes read as a record",
            whole.len()
        );
    }
    assert!(Record::parse(&whole, key.as_str()).is_some());
}

/// Row 6: a record a hand wrote with a valid third line (the hash is integrity, not authenticity) but a field
/// missing, a field twice or a field no binary writes is no record: never a hit, and deleted at the lookup.
#[test]
fn a_rehashed_record_missing_doubling_or_adding_a_field_is_no_record() {
    let rig = Rig::new("h6-fields");
    let key = rig.build();
    let path = record_path(&rig, &key);
    let (head, body) = lines(&path);
    let crafted = [
        (head.clone(), body.replace(",\"facts\":", ",\"factz\":")),
        (head.clone(), body.replacen("{", "{\"facts\":\"x\",", 1)),
        (head.replacen("{", "{\"lane\":\"evil\",", 1), body.clone()),
        (head.replacen("{", "{\"format\":3,", 1), body.clone()),
        (
            head.clone(),
            body.replacen("{", "{\"learned\":[],\"extra\":1,", 1),
        ),
    ];
    for (h, b) in crafted {
        let bytes = rehash(&h, &b);
        assert!(Record::parse(&bytes, key.as_str()).is_none(), "{h}\n{b}");
        fs::write(&path, &bytes).expect("plant");
        assert!(!rig.is_hit(), "a crafted record was served:\n{h}\n{b}");
    }
}

/// Row 6: a record whose entries are out of order is refused; one naming the same blob under two paths (two equal
/// files in a bundle) is a pack like any other, and materialises both.
#[test]
fn entries_reordered_are_refused_and_one_blob_named_twice_materialises_both() {
    let rig = Rig::new("h6-order");
    let key = rig.build();
    let path = record_path(&rig, &key);
    let (head, body) = lines(&path);
    let mut v: serde_json::Value = serde_json::from_str(&body).expect("json");
    let entries = v["entries"].as_array_mut().expect("entries");
    entries.reverse();
    let reversed = rehash(&head, &v.to_string());
    assert!(Record::parse(&reversed, key.as_str()).is_none());
    // The same blob as "Info.plist" and as "Info2.plist".
    let mut v: serde_json::Value = serde_json::from_str(&body).expect("json");
    let entries = v["entries"].as_array_mut().expect("entries");
    let mut twin = entries
        .iter()
        .find(|e| e["path"] == "Info.plist")
        .expect("the plist")
        .clone();
    twin["path"] = "Info2.plist".into();
    entries.push(twin);
    entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    fs::write(&path, rehash(&head, &v.to_string())).expect("plant");
    let served = rig.served();
    assert_eq!(
        (
            served["Info.plist"].as_str(),
            served["Info2.plist"].as_str()
        ),
        ("file 644 plist", "file 644 plist")
    );
}

/// Row 6, writes outside the staging folder: a rehashed record whose paths collide on a case-insensitive or
/// normalisation-insensitive volume (APFS), with a link among them, writes nothing outside its bundle.
#[test]
fn a_crafted_record_never_writes_outside_its_bundle_case_and_normalisation_included() {
    let rig = Rig::new("h6-escape");
    let key = rig.build();
    let path = record_path(&rig, &key);
    let (head, body) = lines(&path);
    let x = hex(b"x");
    let file = |p: &str| serde_json::json!({"kind": "file", "path": p, "sha256": x, "bytes": 1, "exec": false});
    let mut entries = vec![
        serde_json::json!({"kind": "dir", "path": "0dir"}),
        serde_json::json!({"kind": "link", "path": "L", "to": "0dir"}),
        serde_json::json!({"kind": "link", "path": "M", "to": "./."}),
        file("caf\u{e9}"),
        file("cafe\u{301}"),
        file("l/through-the-link"),
        file("m/x"),
    ];
    entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let mut v: serde_json::Value = serde_json::from_str(&body).expect("json");
    v["entries"] = entries.into();
    let bytes = rehash(&head, &v.to_string());
    assert!(
        Record::parse(&bytes, key.as_str()).is_some(),
        "the craft is a record"
    );
    fs::write(&path, bytes).expect("plant");
    let top = rig.root.join("jail");
    let into = top.join("staging");
    fs::create_dir_all(&into).expect("the folder");
    let pack = rig.hit();
    // On a case-insensitive volume `l/` resolves through the link `L` to `0dir/`, and `m/` through `M` to the bundle
    // itself: every write lands inside the bundle. Each file is cloned to a name that must not exist, so where two
    // names are one on the volume (`café` twice) the second is refused and no bundle is made; where they are two,
    // the bundle is whole. Either way nothing is written outside it.
    if let Ok(made) = rig.packs.materialize(&pack, &into) {
        assert!(
            made.join("0dir/through-the-link").is_file()
                || made.join("l/through-the-link").is_file(),
            "{:?}",
            tree(&made)
        );
    } else {
        assert!(!into.join("App.app").exists(), "a partial bundle was left");
    }
    let mut outside = Vec::new();
    for entry in fs::read_dir(&top).expect("jail") {
        let name = entry.expect("entry").file_name();
        if name != "staging" {
            outside.push(name);
        }
    }
    for entry in fs::read_dir(&into).expect("staging") {
        let name = entry.expect("entry").file_name();
        if name != "App.app" {
            outside.push(name);
        }
    }
    assert!(
        outside.is_empty(),
        "the record wrote outside its bundle: {outside:?}"
    );
}

/// A record over a held pack whose blobs are gone, with no lookup in between to drop it (another process's build):
/// the held pack is replaced by this build's, never answered as held.
#[test]
fn a_record_over_a_held_pack_with_a_bad_blob_replaces_it() {
    let rig = Rig::new("h6-record-over-bad");
    let key = rig.build();
    for blob in crate::store::entries(&rig.packs.dir().join(BLOBS)).expect("blobs") {
        fs::remove_file(blob).expect("rm");
    }
    let recorded = rig.record(&key);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.served()["App"], "file 755 binary 1");
}

/// A landed product and a served pack of it give the hashes of the product's files, which a bundle's install stamps
/// come from (`device::stamp`).
#[test]
fn a_pack_gives_the_hashes_of_its_files() {
    let rig = Rig::new("h6-hashes");
    let key = rig.miss();
    let hashes = rig
        .packs
        .land(&rig.app)
        .expect("landed")
        .expect("a bundle")
        .hashes;
    assert_eq!(rig.record(&key), Recorded::Stored);
    assert_ne!(hashes, Hashes::default());
    assert_eq!(rig.hit().hashes(), hashes);
}

/// A blob written through a shared mapping after the lookup hashed it: APFS moves neither of its times until `msync`,
/// so the bundle's own hash of each clone is what refuses it, and no identity check may stand in for that hash. Linux
/// moves both times at a mapping's first write, so a check that trusts them would see it there: macOS runs are the
/// ones that catch such a check coming back.
#[test]
fn a_blob_written_through_a_shared_mapping_after_the_lookup_is_refused_at_the_bundle() {
    use std::os::fd::AsRawFd;
    let rig = Rig::new("h6-mapped");
    rig.build();
    let app = blob_of(&rig, "binary 1");
    fs::set_permissions(&app, fs::Permissions::from_mode(0o644)).expect("chmod");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&app)
        .expect("open");
    let len = "binary 1".len();
    // SAFETY: mmap(2) of the first `len` bytes of a file this test holds open for reading and writing; the mapping is
    // written only within them and unmapped before the file closes.
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(map, libc::MAP_FAILED);
    let pack = rig.hit();
    // SAFETY: the last byte of the `len` mapped above: "binary 1" becomes "binary 2".
    unsafe { *(map as *mut u8).add(len - 1) = b'2' };
    let into = rig.root.join("workspace");
    fs::create_dir_all(&into).expect("the folder");
    let refused = rig.packs.materialize(&pack, &into).map(|_| ());
    // SAFETY: the mapping made above, of `len` bytes, unmapped once.
    unsafe { libc::munmap(map, len) };
    assert_eq!(
        refused.map_err(|e| e.kind()),
        Err(io::ErrorKind::InvalidData)
    );
}
