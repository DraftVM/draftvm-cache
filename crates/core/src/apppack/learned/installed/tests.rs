//! An installed file the build read: kept by its size, its two times and its hash, a change of size seen at once and
//! one of times judged by the bytes, one written after the build started a reason not to record, and the list as it
//! is stored.

use super::*;
use crate::apppack::learned::since::changed_at;
use crate::apppack::learned::tests::learn;
use crate::apppack::learned::tests::{roots, CanonicalOrMake};
use crate::apppack::learned::{changed, Seen};
use crate::apppack::testrepo::{build_db, set_modified};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A checkout with one installed file the build read, one it read outside the key, and its database.
fn installed_rig(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let top = crate::tests::temp(name).canonicalize_or_make();
    let (ws, derived) = (top.join("ws"), top.join("cache/derived"));
    for (file, body) in [
        ("node_modules/foo/ios/Foo.m", "v1"),
        ("ios/Pods/Bar/Bar.h", "header"),
        ("assets/font.ttf", "f"),
    ] {
        fs::create_dir_all(ws.join(file).parent().expect("a parent")).expect("the folder");
        fs::write(ws.join(file), body).expect("the file");
    }
    let node = |rel: &str| format!("N{}", ws.join(rel).display());
    build_db(
        &derived,
        &[
            node("node_modules/foo/ios/Foo.m"),
            node("ios/Pods/Bar/Bar.h"),
            node("assets/font.ttf"),
        ],
    );
    (top.join("cache"), ws, derived)
}

/// The installed files of `list` that changed under `ws`, with no kept hashes.
fn changed_of(list: &[Installed], ws: &Path) -> Vec<String> {
    changed(&[], list, (ws, ws), &mut Seen::none())
}

#[test]
fn an_installed_file_the_build_read_is_kept_by_its_size_times_and_hash_and_a_change_of_bytes_is_seen(
) {
    let (cache, ws, derived) = installed_rig("learned-installed");
    let roots = roots(&ws, &cache, &derived);
    let learnt =
        learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect("the learned inputs");
    let paths: Vec<(&str, u64, &str)> = learnt
        .installed
        .iter()
        .map(|i| (i.path.as_str(), i.stamp.bytes, &i.sha256[..8]))
        .collect();
    // sha256 of "header" and of "v1".
    assert_eq!(
        paths,
        [
            ("ios/Pods/Bar/Bar.h", 6, "1e0584a2"),
            ("node_modules/foo/ios/Foo.m", 2, "3bfc2695")
        ]
    );
    assert_eq!(learnt.hashed.len(), 1);
    assert_eq!(
        changed(
            &learnt.hashed,
            &learnt.installed,
            (&ws, &ws),
            &mut Seen::none()
        ),
        Vec::<String>::new()
    );
    // The list written and read back is the same list, and still passes.
    let again = parse_installed(&installed_bytes(&learnt.installed)).expect("the list");
    assert_eq!(again, learnt.installed);
    // A hand fix of another size; a rewrite of the same size a moment later; the same bytes again; the file gone.
    let foo = ws.join("node_modules/foo/ios/Foo.m");
    fs::write(&foo, "v2 hand fix").expect("the edit");
    assert_eq!(changed_of(&again, &ws), ["node_modules/foo/ios/Foo.m"]);
    fs::write(&foo, "v3").expect("the same size");
    let later = SystemTime::now() + Duration::from_secs(5);
    set_modified(&foo, later);
    assert_eq!(changed_of(&again, &ws), ["node_modules/foo/ios/Foo.m"]);
    fs::write(&foo, "v1").expect("the bytes the build read");
    assert_eq!(changed_of(&again, &ws), Vec::<String>::new());
    fs::remove_file(ws.join("ios/Pods/Bar/Bar.h")).expect("delete");
    assert_eq!(changed_of(&again, &ws), ["ios/Pods/Bar/Bar.h"]);
}

#[test]
fn a_stamp_that_differs_in_size_is_a_change_and_in_any_time_is_judged_by_the_bytes() {
    let (cache, ws, derived) = installed_rig("learned-stamp");
    let roots = roots(&ws, &cache, &derived);
    let learnt =
        learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect("the learned inputs");
    let now = learnt.installed[0].clone();
    assert_eq!(now.path, "ios/Pods/Bar/Bar.h");
    let flip = |n: u32| (n + 1) % 1_000_000_000;
    let s = now.stamp;
    let with = |stamp: Stamp, sha256: &str| Installed {
        stamp,
        sha256: sha256.to_string(),
        ..now.clone()
    };
    let other_sha = "0".repeat(64);
    // Its size: a change, whatever the hash says.
    let longer = Stamp {
        bytes: s.bytes + 1,
        ..s
    };
    assert_eq!(
        changed_of(&[with(longer, &now.sha256)], &ws),
        [now.path.as_str()]
    );
    // Each time: the bytes decide.
    for stamp in [
        Stamp {
            secs: s.secs + 1,
            ..s
        },
        Stamp {
            nanos: flip(s.nanos),
            ..s
        },
        Stamp {
            changed_secs: s.changed_secs + 1,
            ..s
        },
        Stamp {
            changed_nanos: flip(s.changed_nanos),
            ..s
        },
    ] {
        assert!(
            changed_of(&[with(stamp, &now.sha256)], &ws).is_empty(),
            "{stamp:?}"
        );
        assert_eq!(
            changed_of(&[with(stamp, &other_sha)], &ws),
            [now.path.as_str()],
            "{stamp:?}"
        );
    }
    // The stamp as recorded passes on its own: the bytes are not read, so a hash that does not match goes unseen.
    assert!(changed_of(&[with(s, &other_sha)], &ws).is_empty());
}

#[test]
fn an_edit_that_keeps_the_size_and_puts_the_modification_time_back_is_still_seen() {
    // The ceiling the first version named: `touch -r`, or an editor that keeps times. The inode's change time moves.
    let (cache, ws, derived) = installed_rig("learned-time-put-back");
    let roots = roots(&ws, &cache, &derived);
    let learnt =
        learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect("the learned inputs");
    let foo = ws.join("node_modules/foo/ios/Foo.m");
    let written = fs::metadata(&foo)
        .and_then(|m| m.modified())
        .expect("its time");
    fs::write(&foo, "v2").expect("the same size");
    set_modified(&foo, written); // the time put back
    assert_eq!(
        changed_of(&learnt.installed, &ws),
        ["node_modules/foo/ios/Foo.m"]
    );
}

#[test]
fn a_file_the_build_read_that_was_written_after_it_started_is_a_reason_not_to_record() {
    let (cache, ws, derived) = installed_rig("learned-after");
    let roots = roots(&ws, &cache, &derived);
    let before = SystemTime::now() - Duration::from_secs(3600);
    // Every file here was written within the hour: the first in the filter's order is named.
    assert_eq!(
        learn(&roots, &BTreeSet::new(), before, None).expect_err("written after"),
        "assets/font.ttf changed after the build started"
    );
    // One changed exactly at the start may have changed after the build read it: at or after is refused.
    let newest = ["assets/font.ttf", "ios/Pods/Bar/Bar.h"]
        .iter()
        .map(|rel| changed_at(&fs::metadata(ws.join(rel)).expect("metadata")))
        .max()
        .expect("two files");
    let at = newest + Duration::from_secs(60);
    set_modified(&ws.join("node_modules/foo/ios/Foo.m"), at);
    assert_eq!(
        learn(&roots, &BTreeSet::new(), at, None).expect_err("changed at the start"),
        "node_modules/foo/ios/Foo.m changed after the build started"
    );
    assert!(learn(&roots, &BTreeSet::new(), at + Duration::from_nanos(1), None).is_ok());
}

#[test]
fn an_installed_file_the_record_cannot_read_is_a_reason_not_to_record() {
    use std::os::unix::fs::PermissionsExt;
    let (cache, ws, derived) = installed_rig("learned-unreadable");
    let roots = roots(&ws, &cache, &derived);
    let foo = ws.join("node_modules/foo/ios/Foo.m");
    fs::set_permissions(&foo, fs::Permissions::from_mode(0o000)).expect("chmod");
    let why = learn(&roots, &BTreeSet::new(), SystemTime::now(), None).expect_err("unreadable");
    fs::set_permissions(&foo, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(
        why,
        "node_modules/foo/ios/Foo.m: its bytes could not be read at the size and times the record took"
    );
}

#[test]
fn an_installed_list_reads_back_and_anything_else_is_refused() {
    let h = "ab".repeat(32);
    let list = format!(
        "6\t1700000000\t999999999\t1700000001\t5\t16777232:388886182\t{h}\tios/Pods/a\tb.h\n0\t0\t0\t0\t0\t-\t{h}\tnode_modules/x\n"
    );
    let rows = parse_installed(list.as_bytes()).expect("the list");
    assert_eq!(
        rows[0],
        Installed {
            path: "ios/Pods/a\tb.h".into(),
            stamp: Stamp {
                bytes: 6,
                secs: 1_700_000_000,
                nanos: 999_999_999,
                changed_secs: 1_700_000_001,
                changed_nanos: 5,
            },
            clone: Some((16_777_232, 388_886_182)),
            sha256: h.clone(),
        }
    );
    assert_eq!(rows[1].clone, None);
    assert_eq!(
        (rows.len(), installed_bytes(&rows)),
        (2, list.as_bytes().to_vec())
    );
    assert_eq!(parse_installed(b""), Some(vec![]));
    let line = |fields: &str| format!("{fields}\n").replace("H", &h);
    for bad in [
        line("6\t1\t1000000000\t1\t1\t-\tH\tp"),
        line("6\t1\t1\t1\t1000000000\t-\tH\tp"),
        line("6\t1\t1\t1\t1\t-\tH\t../p"),
        line("6\t1\t1\t1\t1\t-\tH\t/abs"),
        line("6\t1\t1\t1\t1\t-\tH\t"),
        line("6\t1\t1\t1\t1\t-\tH"),
        // The third version's seven fields, with no data stream: no list.
        line("6\t1\t1\t1\t1\tH\tp"),
        // The second version's six fields, with no hash, and the first's four: no list.
        line("6\t1\t1\t1\t1\tp"),
        line("6\t1\t1\tp"),
        // A data stream that is not a volume and a stream id, digits, the id not zero.
        line("6\t1\t1\t1\t1\t\tH\tp"),
        line("6\t1\t1\t1\t1\tx:1\tH\tp"),
        line("6\t1\t1\t1\t1\t1:\tH\tp"),
        line("6\t1\t1\t1\t1\t:1\tH\tp"),
        line("6\t1\t1\t1\t1\t1:0\tH\tp"),
        line("6\t1\t1\t1\t1\t-1:5\tH\tp"),
        line("6\t1\t1\t1\t1\t+1:5\tH\tp"),
        line("6\t1\t1\t1\t1\t1:+5\tH\tp"),
        line("6\t1\t1\t1\t1\t1:2:3\tH\tp"),
        line("6\t1\t1\t1\t1\t99999999999:5\tH\tp"),
        // A hash that is not 64 lowercase hex digits.
        line(&format!("6\t1\t1\t1\t1\t-\t{}\tp", "AB".repeat(32))),
        line(&format!("6\t1\t1\t1\t1\t-\t{}\tp", "a".repeat(63))),
        line(&format!("6\t1\t1\t1\t1\t-\t{}\tp", "a".repeat(65))),
        line(&format!("6\t1\t1\t1\t1\t-\t{}g\tp", "a".repeat(63))),
        line("+6\t1\t1\t1\t1\t-\tH\tp"),
        line("\t1\t1\t1\t1\t-\tH\tp"),
        line("6\t-1\t1\t1\t1\t-\tH\tp"),
        line("6\t1\t1\t\t1\t-\tH\tp"),
        line("6\t1\t1\t1\tx\t-\tH\tp"),
        line("99999999999999999999\t1\t1\t1\t1\t-\tH\tp"),
        line("6\t1\t1\t99999999999999999999\t1\t-\tH\tp"),
        line("6\t1\t1\t1\t1\t-\tH\tp\r"),
        line(""),
    ] {
        assert_eq!(parse_installed(bad.as_bytes()), None, "{bad:?}");
    }
    let not_utf8 = [b"6\t1\t1\t1\t1\t-\t".as_slice(), h.as_bytes(), b"\t\xff\n"].concat();
    assert_eq!(parse_installed(&not_utf8), None);
}

#[test]
fn a_pack_s_list_names_its_recording_checkout_and_reads_back() {
    let rows =
        parse_installed(format!("2\t1\t1\t1\t1\t-\t{}\tPods/a.h\n", "ab".repeat(32)).as_bytes())
            .expect("a row");
    let root = Path::new("/Users/x/my app/co");
    let bytes = pack_list_bytes(root, &rows).expect("a list");
    assert!(bytes.starts_with(b"root\t/Users/x/my app/co\n"));
    assert_eq!(
        parse_pack_list(&bytes),
        Some((root.to_path_buf(), rows.clone()))
    );
    // A checkout path the first line cannot hold makes no list.
    for root in ["relative/co", "/a\nb", "/a\rb"] {
        assert_eq!(pack_list_bytes(Path::new(root), &rows), None, "{root:?}");
    }
    let body = installed_bytes(&rows);
    for head in [
        "",
        "root\n",
        "root\trelative\n",
        "root\t/a\rb\n",
        "rot\t/a\n",
        "root /a\n",
    ] {
        let bytes = [head.as_bytes(), &body].concat();
        assert_eq!(parse_pack_list(&bytes), None, "{head:?}");
    }
    // The rows under the first line are read as a checkout's list is.
    assert_eq!(parse_pack_list(b"root\t/a\nnot a row\n"), None);
    assert_eq!(
        parse_pack_list(b"root\t/a\n"),
        Some((PathBuf::from("/a"), vec![]))
    );
}
