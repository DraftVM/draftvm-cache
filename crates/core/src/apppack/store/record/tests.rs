//! A record's two lines: what reads back, what is refused, and what a scan of `apps/keys/` sees.

use super::*;
use crate::apppack::store::tests::{file, head, names, record, store, ABC};
use crate::apppack::store::{Landed, KEYS, TMP};
use std::fs;
use std::io;

#[test]
fn a_record_parses_back_to_itself_and_refuses_every_path_a_bundle_may_not_hold() {
    let key = "a".repeat(64);
    let good = Record {
        head: head("a", "b", 7),
        entries: vec![
            Entry::Dir {
                path: "Empty".into(),
            },
            Entry::Link {
                path: "Frameworks/X.framework/Current".into(),
                to: "Versions/A".into(),
            },
            Entry::File {
                path: "Info.plist".into(),
                sha256: ABC.into(),
                bytes: 3,
                exec: true,
            },
        ],
        learned: vec![
            Learned::Workspace {
                path: "shared/a.cfg".into(),
                sha256: ABC.into(),
            },
            Learned::Outside {
                path: "/opt/tool".into(),
                sha256: ABC.into(),
            },
        ],
        facts: "{\"bundleId\": \"com.x\"}\nline two".into(),
    };
    let bytes = good.to_bytes();
    assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 3);
    assert_eq!(Record::parse(&bytes, &key), Some(good.clone()));
    let with = |change: &dyn Fn(&mut Record)| {
        let mut r = good.clone();
        change(&mut r);
        Record::parse(&r.to_bytes(), &key)
    };
    let path = |p: &'static str| move |r: &mut Record| r.entries[2] = file(p, ABC, 3);
    let only = |p: &'static str| move |r: &mut Record| r.entries = vec![file(p, ABC, 3)];
    let refused: [&dyn Fn(&mut Record); 24] = [
        &|r| {
            r.entries[1] = Entry::Dir {
                path: "Empty".into(),
            }
        }, // the same path twice
        &only("../Info.plist"),
        &only("/Info.plist"),
        &only("a//b"),
        &only("a/./b"),
        &only(""),
        &only("a\0b"),
        &path("Frameworks/X.framework/Current/under-a-link"),
        &path("Empty"), // not after the entry before it: unsorted or twice
        &|r| r.entries[2] = file("Info.plist", "ABC", 3),
        &|r| r.entries[2] = file("Info.plist", &ABC.to_uppercase(), 3),
        &|r| {
            r.entries[1] = Entry::Link {
                path: "F".into(),
                to: "/etc/passwd".into(),
            }
        },
        &|r| {
            r.entries[1] = Entry::Link {
                path: "F".into(),
                to: "a/../../up".into(),
            }
        },
        &|r| {
            r.entries[1] = Entry::Link {
                path: "F".into(),
                to: String::new(),
            }
        },
        &|r| r.entries[0] = Entry::Dir { path: "..".into() },
        &|r| {
            r.learned[0] = Learned::Workspace {
                path: "../out".into(),
                sha256: ABC.into(),
            }
        },
        &|r| {
            r.learned[1] = Learned::Outside {
                path: "relative".into(),
                sha256: ABC.into(),
            }
        },
        &|r| {
            r.learned[1] = Learned::Outside {
                path: "/opt/tool".into(),
                sha256: "short".into(),
            }
        },
        &|r| r.head.app = "a/App.app".into(),
        &|r| r.head.app = "App.framework".into(),
        &|r| r.head.target = "short".into(),
        &|r| r.head.inputs = "short".into(),
        &|r| r.head.installed = "short".into(),
        &|r| r.facts = "x".repeat(4097),
    ];
    for (n, change) in refused.iter().enumerate() {
        assert_eq!(with(*change), None, "case {n}");
    }
    assert!(with(&|r| r.facts = "x".repeat(4096)).is_some());
    assert!(with(&only("a/b")).is_some());
    assert!(with(&|r| r.entries[2] = file("Frameworks/X.framework/Currently", ABC, 3)).is_some());
    // Bytes that are not the two lines `to_bytes` writes.
    let text = String::from_utf8(bytes.clone()).expect("utf-8");
    for bad in [
        text.replace("\"lane\"", "\"lane2\""),
        format!("{text}\n"),
        text.replacen('\n', "", 1),
        text.trim_end().to_string(),
    ] {
        assert_eq!(Record::parse(bad.as_bytes(), &key), None, "{bad}");
    }
    assert_eq!(
        Head::parse(text.lines().next().expect("the head").as_bytes(), &key),
        Some(good.head)
    );
}

#[test]
fn a_scan_reads_each_record_s_head_and_the_newest_of_a_target_is_by_its_build_s_time() {
    let s = store("st-newest");
    for (key, target, at) in [
        ("a", "1", 30),
        ("b", "1", 50),
        ("c", "2", 90),
        ("d", "1", 40),
    ] {
        s.put(&record(key, target, at, vec![])).expect("put");
    }
    fs::write(s.dir.join(KEYS).join("e".repeat(64)), "torn").expect("a torn file");
    // The last hit's time is not the build's: touching the oldest does not make it the newest.
    s.touch(&"a".repeat(64));
    assert_eq!(s.newest_of(&"1".repeat(64)).map(|h| h.at_unix_ms), Some(50));
    assert_eq!(
        s.newest_of(&"2".repeat(64)).map(|h| h.key),
        Some("c".repeat(64))
    );
    assert_eq!(s.newest_of(&"3".repeat(64)), None);
    // Two builds in one millisecond: the answer is still one, the same on every scan.
    s.put(&record("f", "1", 50, vec![])).expect("put");
    assert_eq!(
        s.newest_of(&"1".repeat(64)).map(|h| h.key),
        Some("f".repeat(64))
    );
}

#[test]
fn a_record_whose_head_a_scan_could_not_read_is_never_written() {
    let s = store("st-longhead");
    let fits = |lane: usize| {
        let mut r = record("a", "1", 1, vec![]);
        r.head.lane = "l".repeat(lane);
        (
            r.to_bytes()
                .iter()
                .position(|&b| b == b'\n')
                .expect("a head"),
            r,
        )
    };
    // The head's line with its line break is at most the 4096 bytes a scan reads.
    let (len, _) = fits(0);
    let (at, widest) = fits(4095 - len);
    let (past, too_wide) = fits(4096 - len);
    assert_eq!((at, past), (4095, 4096));
    assert_eq!(
        s.put(&too_wide).expect_err("too wide").kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(
        (names(&s.dir.join(KEYS)), names(&s.dir.join(TMP))),
        (vec![], vec![])
    );
    assert_eq!(s.put(&widest).expect("put"), Landed::New);
    assert_eq!(s.newest_of(&"1".repeat(64)), Some(widest.head));
}

#[test]
fn a_record_with_one_bit_flipped_is_no_record() {
    // Flipping each bit of an unchecked record: 292 of 3,472 still parsed, as another pack. The third
    // line is the hash of the first two, so every flip is refused, in the lines and in the hash itself.
    let key = "a".repeat(64);
    let whole = record(
        "a",
        "b",
        7,
        vec![file("App", ABC, 3), file("Info.plist", ABC, 5)],
    );
    let bytes = whole.to_bytes();
    assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 3);
    assert_eq!(Record::parse(&bytes, &key), Some(whole));
    for at in 0..bytes.len() * 8 {
        let mut flipped = bytes.clone();
        flipped[at / 8] ^= 1 << (at % 8);
        assert_eq!(Record::parse(&flipped, &key), None, "bit {at}");
    }
    // And every prefix: a record cut by a power loss.
    for cut in 0..bytes.len() {
        assert_eq!(Record::parse(&bytes[..cut], &key), None, "cut at {cut}");
    }
}

#[test]
fn a_record_holds_at_most_a_hundred_thousand_entries() {
    let key = "a".repeat(64);
    let dirs = |n: usize| {
        (0..n)
            .map(|i| Entry::Dir {
                path: format!("d{i:06}"),
            })
            .collect::<Vec<_>>()
    };
    assert!(Record::parse(&record("a", "b", 1, dirs(100_000)).to_bytes(), &key).is_some());
    assert_eq!(
        Record::parse(&record("a", "b", 1, dirs(100_001)).to_bytes(), &key),
        None
    );
}
