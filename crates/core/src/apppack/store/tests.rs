//! The app store's files: blobs, records and the reaper, each through `Store`'s own functions on a temporary folder.

mod refused;

use super::*;
use crate::apppack::manifest::Mode;
pub(super) use crate::apppack::testrepo::names;
use crate::apppack::testrepo::set_modified;
use std::time::Duration;

/// printf abc | shasum -a 256
pub(super) const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

pub(super) fn store(name: &str) -> Store {
    let dir = crate::tests::temp(name);
    let _ = fs::remove_dir_all(&dir);
    Store::open(dir).expect("the store")
}

pub(super) fn head(key: &str, target: &str, at: u64) -> Head {
    Head {
        key: key.repeat(64),
        target: target.repeat(64),
        lane: "lane-1".into(),
        at_unix_ms: at,
        app: "App.app".into(),
        inputs: "0".repeat(64),
        installed: "0".repeat(64),
    }
}

pub(super) fn record(key: &str, target: &str, at: u64, entries: Vec<Entry>) -> Record {
    Record {
        head: head(key, target, at),
        entries,
        learned: Vec::new(),
        facts: String::new(),
    }
}

pub(super) fn file(path: &str, sha256: &str, bytes: u64) -> Entry {
    Entry::File {
        path: path.into(),
        sha256: sha256.into(),
        bytes,
        exec: false,
    }
}

pub(super) fn age(path: &Path, now: SystemTime, secs: u64) {
    set_modified(path, now - Duration::from_secs(secs));
}

#[test]
fn opening_makes_the_store_s_four_folders_owner_only_and_a_second_open_changes_nothing() {
    let s = store("st-open");
    s.land_bytes(b"abc").expect("a blob");
    let again = Store::open(s.dir.clone()).expect("the store again");
    let four = ["blobs", "keys", "seen", "tmp"];
    assert_eq!(names(&again.dir), four);
    assert_eq!(names(&again.dir.join(BLOBS)), [ABC]);
    let keys = fs::metadata(again.dir.join(KEYS)).expect("keys");
    assert_eq!(keys.permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_file_lands_under_the_hash_of_its_bytes_read_only_and_a_later_write_to_the_source_never_reaches_it(
) {
    let s = store("st-land");
    let src = s.dir.join("src");
    fs::write(&src, "abc").expect("the source");
    assert_eq!(s.land_file(&src).expect("landed"), (ABC.to_string(), 3));
    fs::write(&src, "changed").expect("the later write");
    assert_eq!(fs::read(s.blob(ABC)).expect("the blob"), b"abc");
    assert!(s.blob_whole(ABC, 3));
    assert_eq!(
        fs::metadata(s.blob(ABC))
            .expect("the blob")
            .permissions()
            .mode()
            & 0o777,
        0o444
    );
    // The same bytes again: one blob, nothing left in tmp/, and the blob's time moved to now.
    age(&s.blob(ABC), SystemTime::now(), 7200);
    fs::write(&src, "abc").expect("the source again");
    assert_eq!(s.land_file(&src).expect("landed again").0, ABC);
    assert_eq!(s.land_bytes(b"abc").expect("landed as bytes"), ABC);
    let touched = fs::metadata(s.blob(ABC))
        .and_then(|m| m.modified())
        .expect("the time");
    assert!(touched.elapsed().expect("not in the future") < Duration::from_secs(3600));
    assert_eq!(
        (names(&s.dir.join(BLOBS)), names(&s.dir.join(TMP))),
        (vec![ABC.to_string()], vec![])
    );
}

/// A blob new to the store is as young as its landing, whatever the source's time: on APFS the copy is a clone, which
/// keeps it, and a reaper running beside the record would else take the blob before its key lands.
#[test]
fn a_file_landed_new_is_young_however_old_its_source() {
    let s = store("st-young");
    let src = s.dir.join("src");
    fs::write(&src, "abc").expect("the source");
    age(&src, SystemTime::now(), 86_400);
    s.land_file(&src).expect("landed");
    let at = fs::metadata(s.blob(ABC))
        .and_then(|m| m.modified())
        .expect("the time");
    assert!(at.elapsed().expect("not in the future") < Duration::from_secs(3600));
}

#[test]
fn a_blob_is_whole_only_when_its_bytes_hash_to_its_name_and_have_the_recorded_length() {
    let s = store("st-whole");
    s.land_bytes(b"abc").expect("a blob");
    assert_eq!(
        [
            s.blob_whole(ABC, 3),
            s.blob_whole(ABC, 4),
            s.blob_whole(&"1".repeat(64), 3)
        ],
        [true, false, false]
    );
    fs::set_permissions(s.blob(ABC), fs::Permissions::from_mode(0o644)).expect("writable");
    fs::write(s.blob(ABC), "abd").expect("the corruption");
    assert!(!s.blob_whole(ABC, 3));
    assert_eq!(s.read_blob(ABC, 3), None);
}

#[test]
fn a_file_that_cannot_land_leaves_nothing_in_the_store() {
    let s = store("st-noland");
    assert!(s.land_file(&s.dir.join("absent")).is_err());
    assert_eq!(
        (names(&s.dir.join(BLOBS)), names(&s.dir.join(TMP))),
        (vec![], vec![])
    );
}

#[test]
fn a_record_is_put_once_and_the_first_writer_s_stays() {
    let s = store("st-put");
    let first = record("a", "b", 1, vec![file("App", ABC, 3)]);
    assert_eq!(s.put(&first).expect("put"), Landed::New);
    let second = record("a", "b", 2, vec![file("Other", ABC, 3)]);
    assert_eq!(s.put(&second).expect("put again"), Landed::Held);
    assert_eq!(s.get(&"a".repeat(64)), Held::Whole(Box::new(first)));
    assert_eq!(s.get(&"c".repeat(64)), Held::Absent);
    assert_eq!(names(&s.dir.join(TMP)), Vec::<String>::new());
}

#[test]
fn a_torn_or_foreign_record_is_no_record_and_is_deleted_so_the_next_put_lands() {
    let s = store("st-torn");
    let whole = record("a", "b", 1, vec![file("App", ABC, 3)]);
    let bytes = whole.to_bytes();
    let key = "a".repeat(64);
    for torn in [
        &bytes[..bytes.len() - 1],
        &bytes[..bytes.len() / 2],
        &b""[..],
        &b"{}\n{}\n"[..],
    ] {
        fs::write(s.dir.join(KEYS).join(&key), torn).expect("the torn file");
        assert_eq!(s.get(&key), Held::Torn);
        assert_eq!(names(&s.dir.join(KEYS)), Vec::<String>::new());
    }
    // A whole record under another key's name is not that key's record.
    fs::write(s.dir.join(KEYS).join("c".repeat(64)), &bytes).expect("the misnamed file");
    assert_eq!(s.get(&"c".repeat(64)), Held::Torn);
    assert_eq!(s.put(&whole).expect("put"), Landed::New);
    assert_eq!(s.get(&key), Held::Whole(Box::new(whole)));
}

#[test]
fn dropping_a_blob_deletes_it_and_every_record_naming_it_and_no_other() {
    let s = store("st-drop");
    let other = s.land_bytes(b"other").expect("a blob");
    s.land_bytes(b"abc").expect("a blob");
    s.put(&record("a", "1", 1, vec![file("App", ABC, 3)]))
        .expect("put");
    s.put(&record("b", "1", 2, vec![file("App", &other, 5)]))
        .expect("put");
    let mut by_inputs = record("c", "1", 3, vec![]);
    by_inputs.head.inputs = ABC.into();
    s.put(&by_inputs).expect("put");
    let mut by_installed = record("d", "1", 4, vec![]);
    by_installed.head.installed = ABC.into();
    s.put(&by_installed).expect("put");
    // The blob goes bad (a blob that is whole is never dropped). The keys of the records deleted, for the log.
    fs::set_permissions(s.blob(ABC), fs::Permissions::from_mode(0o644)).expect("writable");
    fs::write(s.blob(ABC), "abd").expect("the corruption");
    assert_eq!(
        s.drop_blob(ABC),
        ["a".repeat(64), "c".repeat(64), "d".repeat(64)]
    );
    assert_eq!(names(&s.dir.join(KEYS)), ["b".repeat(64)]);
    assert_eq!(names(&s.dir.join(BLOBS)), std::slice::from_ref(&other));
    assert_eq!(s.drop_blob(ABC), Vec::<String>::new()); // again: the same state, nothing to report
    assert_eq!(s.drop_blob(""), Vec::<String>::new()); // no blob has no name: nothing matches it
    assert_eq!(names(&s.dir.join(KEYS)), ["b".repeat(64)]);
    assert_eq!(names(&s.dir.join(BLOBS)), [other]);
}

#[test]
fn an_input_list_reads_back_row_for_row_and_anything_else_is_refused() {
    let rows = vec![
        Row {
            path: "a\tb.txt".into(),
            id: "1".repeat(40),
            mode: Mode::File,
        },
        Row {
            path: "bin/run".into(),
            id: "2".repeat(40),
            mode: Mode::Exec,
        },
        Row {
            path: "link".into(),
            id: "link:abc".into(),
            mode: Mode::Link,
        },
        Row {
            path: "sub".into(),
            id: "3".repeat(40),
            mode: Mode::Gitlink,
        },
    ];
    let bytes = inputs_bytes(&rows);
    assert_eq!(parse_inputs(&bytes), Some(rows));
    assert_eq!(parse_inputs(b""), Some(vec![]));
    for bad in [
        &b"x\tid\tpath\n"[..],
        b"0\tid\n",
        b"0\t\tpath\n",
        b"0\tid\t\n",
        b"0 id path\n",
        b"0\tid\t\xff\n",
        b"\n",
    ] {
        assert_eq!(parse_inputs(bad), None, "{bad:?}");
    }
}

#[test]
fn a_name_under_blobs_that_is_no_whole_blob_is_replaced_at_the_next_landing() {
    let s = store("st-badname");
    // A torn blob, then a folder: neither is trusted because the name is taken.
    fs::write(s.blob(ABC), "ab").expect("a torn blob");
    assert_eq!(s.land_bytes(b"abc").expect("landed"), ABC);
    assert!(s.blob_whole(ABC, 3));
    fs::remove_file(s.blob(ABC)).expect("delete");
    fs::create_dir_all(s.blob(ABC).join("inside")).expect("a folder at a blob's name");
    let src = s.dir.join("src");
    fs::write(&src, "abc").expect("the source");
    assert_eq!(s.land_file(&src).expect("landed"), (ABC.to_string(), 3));
    assert!(s.blob_whole(ABC, 3));
    assert_eq!(names(&s.dir.join(TMP)), Vec::<String>::new());
}

#[test]
fn a_temporary_file_a_killed_build_left_under_this_pid_does_not_fail_the_next() {
    let s = store("st-leftover");
    let name = s.tmp_numbered(7);
    fs::write(&name, "left by a build that was killed").expect("the leftover");
    fs::set_permissions(&name, fs::Permissions::from_mode(0o444)).expect("read-only");
    assert_eq!(s.tmp_numbered(7), name);
    assert!(!name.exists());
    assert_ne!(s.tmp(), s.tmp());
}

#[test]
fn a_blob_that_is_whole_now_is_not_dropped_and_neither_are_the_records_naming_it() {
    // The lookup that found it missing raced a record that has since landed it.
    let s = store("st-nodrop");
    s.land_bytes(b"abc").expect("a blob");
    s.put(&record("a", "1", 1, vec![file("App", ABC, 3)]))
        .expect("put");
    assert_eq!(s.drop_blob(ABC), Vec::<String>::new());
    assert_eq!(
        (names(&s.dir.join(KEYS)).len(), s.blob_whole(ABC, 3)),
        (1, true)
    );
}

#[test]
fn of_packs_recorded_in_one_millisecond_the_newest_is_the_one_of_the_greatest_key() {
    // Which one a folder lists last is the file system's to say: the miss must name the same pack every time.
    let listed = |keys: &[&str]| {
        let heads = keys.iter().map(|k| head(k, "1", 7));
        newest(heads.chain([head("f", "1", 6)])).map(|h| h.key)
    };
    for order in [["3", "a", "7"], ["a", "7", "3"], ["7", "3", "a"]] {
        assert_eq!(listed(&order), Some("a".repeat(64)), "{order:?}");
    }
    assert_eq!(newest([].into_iter()), None);
    // And through the store: this target's, never another's or an older one.
    let s = store("st-newest-tie");
    for (key, target, at) in [("3", "1", 7), ("a", "1", 7), ("d", "2", 8), ("6", "1", 6)] {
        s.put(&record(key, target, at, vec![])).expect("put");
    }
    assert_eq!(
        s.newest_of(&"1".repeat(64)).map(|h| h.key),
        Some("a".repeat(64))
    );
}

#[test]
fn a_record_that_cannot_be_linked_is_an_error_and_never_reads_as_held() {
    let s = store("st-link-fails");
    fs::remove_dir(s.dir.join(KEYS)).expect("no keys folder");
    assert!(s.put(&record("a", "1", 1, vec![])).is_err());
    assert_eq!(names(&s.dir.join("tmp")), Vec::<String>::new());
}

#[test]
fn a_blob_is_read_only_when_all_of_it_fits_the_bound_and_hashes_to_its_name() {
    let s = store("st-read-blob");
    let id = s.land_bytes(b"abc").expect("landed");
    assert_eq!(id, ABC);
    assert_eq!(s.read_blob(ABC, 3), Some(b"abc".to_vec()));
    assert_eq!(s.read_blob(ABC, 2), None);
    // Bytes after the ones that hash to the name: the blob is not the one named, at exactly the bound too.
    fs::remove_file(s.blob(ABC)).expect("delete");
    fs::write(s.blob(ABC), b"abcd").expect("a longer file under the name");
    assert_eq!(s.read_blob(ABC, 3), None);
    assert_eq!(s.read_blob(ABC, 4), None);
}

#[test]
fn the_fuzz_entry_gives_each_reader_its_input_by_the_first_byte() {
    use crate::apppack::fuzz_parsers;
    let pick = |which: u8, input: &[u8]| fuzz_parsers(&[&[which], input].concat());
    let index = format!("H 100644 {} 0\ta.txt\0", "a".repeat(40));
    let whole = record("0", "1", 1, vec![]).to_bytes();
    let inputs = inputs_bytes(&[Row {
        path: "a.txt".into(),
        id: "a".repeat(40),
        mode: Mode::File,
    }]);
    // Each reader's own input reads, and reads under no other reader, but that an index entry is also a path.
    let own: [&[u8]; 8] = [
        index.as_bytes(),
        b"a\"\0",
        &whole,
        &inputs,
        b"2F61\n",
        b"root\t/co\n3\t1\t1\t1\t1\t-\taaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\tPods/a.h\n",
        b"module.exports = {};\n",
        b"m.c\n{ \"directory\": \"/w\", \"file\": \"m.c\", \"arguments\": [\"clang\"]},\n",
    ];
    for (which, input) in own.iter().enumerate() {
        for other in 0..8 {
            let reads = other as usize == which || (which, other) == (0, 1);
            assert_eq!(pick(other, input), reads, "{which} read by {other}");
        }
        // The byte wraps: 8 is the first reader again.
        assert!(pick(which as u8 + 8, input), "{which}, wrapped");
        assert!(pick(which as u8 + 16, input), "{which}, wrapped twice");
    }
    assert!(!fuzz_parsers(b""));
}

/// A blob is bad for sure when it is gone, a folder, a link or other bytes; a read that may pass (an I/O error, an
/// interrupt, too many open files, no memory) is no verdict, so `drop_blob` and `record` delete no pack for it.
#[test]
fn a_blob_is_bad_only_for_sure_and_a_read_that_may_pass_is_no_verdict() {
    let s = store("st-bad");
    let id = s.land_bytes(b"whole").expect("a blob");
    assert!(!s.bad(&id));
    let gone = format!("{:x}", Sha256::digest(b"never landed"));
    assert!(s.bad(&gone));
    fs::create_dir_all(s.blob(&"f".repeat(64))).expect("a folder");
    assert!(s.bad(&"f".repeat(64)));
    std::os::unix::fs::symlink(s.blob(&id), s.blob(&"e".repeat(64))).expect("a link");
    assert!(s.bad(&"e".repeat(64)));
    for transient in [
        libc::EIO,
        libc::EINTR,
        libc::EMFILE,
        libc::ENFILE,
        libc::EAGAIN,
        libc::ENOMEM,
    ] {
        assert!(
            may_pass(&io::Error::from_raw_os_error(transient)),
            "{transient}"
        );
    }
    for permanent in [libc::ENOENT, libc::ELOOP, libc::EACCES, libc::EISDIR] {
        assert!(
            !may_pass(&io::Error::from_raw_os_error(permanent)),
            "{permanent}"
        );
    }
}
