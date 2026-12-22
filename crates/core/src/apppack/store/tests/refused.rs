//! What the store refuses to read or to be: a key that is no regular file, a store's folder that is a link.

use super::store;
use crate::apppack::store::{trusted, Held};
use std::fs;
use std::io;

/// A link under a key is no record of ours: deleted, and the key reads as torn, never as absent with the link left
/// to win over every later record.
#[test]
fn a_link_under_a_key_is_deleted_and_reads_as_torn() {
    let s = store("st-key-link");
    let key = "a".repeat(64);
    fs::write(s.dir.join("elsewhere"), "{}").expect("a file");
    std::os::unix::fs::symlink(s.dir.join("elsewhere"), s.key(&key)).expect("the link");
    assert_eq!(s.get(&key), Held::Torn);
    assert!(fs::symlink_metadata(s.key(&key)).is_err());
    assert_eq!(s.get(&key), Held::Absent);
}

/// A link that names nothing where the store's folder goes is refused as untrusted, as any link is.
#[test]
fn a_link_to_nothing_where_the_store_goes_is_not_trusted() {
    let top = crate::tests::scratch("st-trust-dangling");
    std::os::unix::fs::symlink(top.join("none"), top.join("apps")).expect("the link");
    let refused = trusted(&top.join("apps")).expect_err("a link");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
}
