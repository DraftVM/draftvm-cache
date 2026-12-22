//! llbuild's record of a file it read, decoded from the bytes Xcode wrote, and the records of a kept tree's database.

use super::*;
use crate::apppack::testrepo::{build_db, existing_input, record};
use crate::tests::scratch;

/// Real values' first 53 bytes, from `rule_results` of kept trees built 2026-11-25 (27.2: a `main.swift` of 29 bytes)
/// and 2026-11-18 (26.6: an `a.m` of 50), each checked against `stat` of its file then; and 27.2's for a folder.
const SWIFT_27_2: &str =
    "020100000000000000000000000000000000000000A4810000000000001D00000000000000A7F6066B000000\
                          0001C4251E00000000";
const OBJC_26_6: &str =
    "020100000000000000000000000000000000000000A4810000000000003200000000000000D23DFD6A000000\
                         008A4AD93800000000";
const FOLDER_27_2: &str =
    "020100000000000000000000000000000000000000E8410000000000006000000000000000A8F6066B000000\
                           0044B2311900000000";

fn bytes(hex: &str) -> Vec<u8> {
    unhex(hex).unwrap()
}

#[test]
fn an_existing_inputs_record_reads_as_its_size_and_time_on_both_xcodes() {
    let swift = FileInfo::decode(&bytes(SWIFT_27_2));
    assert_eq!(
        swift,
        Some(FileInfo {
            size: 29,
            secs: 1_795_618_471,
            nanos: 505_791_489
        })
    );
    let objc = FileInfo::decode(&bytes(OBJC_26_6));
    assert_eq!(
        objc,
        Some(FileInfo {
            size: 50,
            secs: 1_794_981_330,
            nanos: 953_764_490
        })
    );
}

/// No record unless every field this layout fixes reads as it: a folder's mode, another kind (5, a folder's tree
/// signature), two `FileInfo`s, a device or an inode not 0, and a value cut anywhere before its nanoseconds' end.
#[test]
fn a_value_that_does_not_read_as_this_layout_is_no_record() {
    assert_eq!(FileInfo::decode(&bytes(FOLDER_27_2)), None);
    let real = bytes(SWIFT_27_2);
    let changed = |at: usize, to: u8| {
        let mut v = real.clone();
        v[at] = to;
        FileInfo::decode(&v)
    };
    assert_eq!(changed(0, 5), None);
    assert_eq!(changed(1, 2), None);
    assert_eq!(changed(5, 1), None);
    assert_eq!(changed(13, 1), None);
    for len in 0..real.len() {
        assert_eq!(FileInfo::decode(&real[..len]), None, "cut at {len}");
    }
    assert!(FileInfo::decode(&real).is_some());
}

/// A file holds its record when its size, seconds and nanoseconds are the record's, and not when any one moved.
#[test]
fn a_file_holds_its_record_only_with_the_same_size_seconds_and_nanoseconds() {
    let d = scratch("file-info-holds");
    let f = d.join("Kit.h");
    fs::write(&f, "#define K 1\n").unwrap();
    let at = std::time::UNIX_EPOCH + std::time::Duration::new(1_795_618_471, 505_791_489);
    fs::File::open(&f).unwrap().set_modified(at).unwrap();
    let meta = fs::metadata(&f).unwrap();
    let info = FileInfo::decode(&existing_input(&meta)).unwrap();
    assert!(info.holds(&meta));
    for other in [
        FileInfo { size: 13, ..info },
        FileInfo {
            secs: info.secs + 1,
            ..info
        },
        FileInfo {
            nanos: info.nanos ^ 1,
            ..info
        },
    ] {
        assert!(!other.holds(&meta), "{other:?}");
    }
}

/// A record at a whole second is none: archives with fixed times (a reproducible build's zip, a tarball's whole
/// seconds) give every version of a file the same one, so a same-size change would read as the file recorded.
#[test]
fn a_record_at_a_whole_second_is_no_record() {
    let d = scratch("file-info-whole-second");
    let f = d.join("Kit.h");
    fs::write(&f, "#define K 1\n").unwrap();
    let whole = std::time::UNIX_EPOCH + std::time::Duration::from_secs(315_532_800);
    fs::File::open(&f).unwrap().set_modified(whole).unwrap();
    let meta = fs::metadata(&f).unwrap();
    assert_eq!(FileInfo::decode(&existing_input(&meta)), None);
}

/// The records of a kept tree's database by the path `read` gives each node (`x/..` walked, a trailing `/` folded):
/// a node with no record is no key, one whose value reads as none is `None`, and two nodes of one file whose records
/// differ are `None`.
#[test]
fn a_databases_records_are_keyed_by_the_files_path_and_disagreeing_ones_are_none() {
    let d = scratch("file-info-records").canonicalize().unwrap();
    let derived = d.join("dd");
    let (kit, folder, twice, unrecorded) = (
        d.join("Kit.h"),
        d.join("Pods"),
        d.join("Twice.h"),
        d.join("No.h"),
    );
    fs::create_dir_all(&folder).unwrap();
    for f in [&kit, &twice, &unrecorded] {
        fs::write(f, "x").unwrap();
    }
    let walked = format!("N{}/../Twice.h", folder.display());
    let keys = [
        format!("N{}", kit.display()),
        format!("N{}/", folder.display()),
        format!("N{}", twice.display()),
        walked.clone(),
        format!("N{}", unrecorded.display()),
    ];
    build_db(&derived, &keys);
    let meta = fs::metadata(&kit).unwrap();
    record(&derived, &keys[0], &existing_input(&meta));
    record(&derived, &keys[1], &bytes(FOLDER_27_2));
    record(&derived, &keys[2], &existing_input(&meta));
    let mut other = existing_input(&meta);
    other[29] ^= 1;
    record(&derived, &walked, &other);
    let db = derived.join("Build/Intermediates.noindex/XCBuildData/build.db");
    let got = records(&db, 100).unwrap();
    let key = |p: &Path| p.display().to_string();
    assert_eq!(
        got.get(&key(&kit)),
        Some(&FileInfo::decode(&existing_input(&meta)))
    );
    assert_eq!(got.get(&key(&folder)), Some(&None));
    assert_eq!(got.get(&key(&twice)), Some(&None));
    assert_eq!(got.get(&key(&unrecorded)), None);
    assert_eq!(got.len(), 3);
    assert_eq!(records(&db, 2), None);
}

/// The query's output read line by line: a line with no `|` or a key that is no hex is no answer; a value that is no
/// hex is no record.
#[test]
fn a_row_that_is_not_a_key_and_a_value_is_no_answer() {
    assert_eq!(parse(b"2F61\n", 10), None);
    let none = parse(b"2F61|zz\n", 10).unwrap();
    assert_eq!(none.get("/a"), Some(&None));
    assert_eq!(parse(b"2F61|00\n2F62|00\n", 1), None);
}

#[test]
#[ignore = "needs a kept tree a given Xcode built: xcode-record-check.sh runs it"]
fn a_record_this_xcode_wrote_reads_back_as_its_file() {
    let var = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    let (Some(tree), Some(file)) = (var("DRAFTVM_RECORD_TREE"), var("DRAFTVM_RECORD_FILE")) else {
        eprintln!("DRAFTVM_RECORD_TREE or DRAFTVM_RECORD_FILE unset: nothing read");
        return;
    };
    let file = file.canonicalize().unwrap();
    let got = records(&tree.join(super::super::BUILD_DB), 1 << 30).unwrap();
    let record = got.get(file.to_str().unwrap());
    let info = record.copied().flatten();
    let meta = fs::metadata(&file).unwrap();
    assert!(
        info.is_some_and(|i| i.holds(&meta)),
        "the record of {} is {record:?}, the file {} bytes at {:?}",
        file.display(),
        meta.len(),
        meta.modified()
    );
    println!("the record of {} reads back equal", file.display());
}
