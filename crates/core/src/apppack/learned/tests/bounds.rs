//! The byte bound on hashing learned inputs: direct, through a link, and shared across a lookup.

use super::super::{changed, hash_learned, ErrorKind, Learned, Seen, CAPS};
use super::CanonicalOrMake;
use std::fs;

#[test]
fn a_learned_input_over_its_byte_bound_is_refused_unread_directly_and_through_a_link() {
    let top = crate::tests::temp("learned-over-cap").canonicalize_or_make();
    let big = top.join("big.bin");
    let file = fs::File::create(&big).expect("sparse file");
    file.set_len(CAPS.bytes + 1).expect("set_len");
    let link = top.join("big-link.bin");
    std::os::unix::fs::symlink("big.bin", &link).expect("symlink");
    for path in [&big, &link] {
        let err = hash_learned(path, CAPS.bytes).expect_err("over cap");
        assert_eq!(err.kind(), ErrorKind::InvalidData, "{}", path.display());
    }
    // The real SHA-256 of (256 << 20) + 1 zero bytes, so an unbounded read would match and pass `unchanged_within`.
    let zeros_sha = "da6ce8755151acd05195db67ebce3ee0fb5f4012e71e821cc5750f3304eaf41e";
    let entry = Learned::Workspace {
        path: "big-link.bin".into(),
        sha256: zeros_sha.into(),
    };
    assert_eq!(
        changed(&[entry], &[], (&top, &top), &mut Seen::none()),
        ["big-link.bin"]
    );
    // And the lookup's byte budget is shared across hashed inputs: each file read charges `left`, even on mismatch.
    fs::write(top.join("a.txt"), "abc").expect("a");
    fs::write(top.join("b.txt"), "abc").expect("b");
    let abc_sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let a = Learned::Workspace {
        path: "a.txt".into(),
        sha256: abc_sha.into(),
    };
    let b = Learned::Workspace {
        path: "b.txt".into(),
        sha256: abc_sha.into(),
    };
    let mut left = 5;
    assert!(a.unchanged_within(&top, &mut left));
    assert_eq!(left, 2);
    assert!(!b.unchanged_within(&top, &mut left));
    assert_eq!(left, 2);
    let wrong = Learned::Workspace {
        path: "a.txt".into(),
        sha256: "0".repeat(64),
    };
    let mut left = 5;
    assert!(!wrong.unchanged_within(&top, &mut left));
    assert_eq!(left, 2);
    assert!(!b.unchanged_within(&top, &mut left));
}
