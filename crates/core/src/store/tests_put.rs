use super::tests::{files, scratch, value, KEY};
use super::*;

/// The same bytes again are the same value even when they are not a whole one: a torn value is replaced only by a
/// different one.
#[test]
fn the_same_bytes_again_are_the_same_value_whole_or_not() {
    let d = scratch("same-torn");
    let s = Store::open(&d).unwrap().0;
    assert_eq!(s.put_value(&[9; 65], b"").unwrap(), Put::New);
    assert_eq!(s.put_value(&[9; 65], b"").unwrap(), Put::Same);
}

#[test]
fn the_first_value_for_a_key_wins() {
    let d = scratch("first");
    let s = Store::open(&d).unwrap().0;
    let (first, second) = (value(b"first"), value(b"second"));
    assert_eq!(s.put_value(&KEY, &first).unwrap(), Put::New);
    assert_eq!(s.put_value(&KEY, &first).unwrap(), Put::Same);
    assert_eq!(s.put_value(&KEY, &second).unwrap(), Put::Dropped);
    assert_eq!(s.get_value(&KEY).unwrap(), Some(first));
    assert_eq!(s.get_value(&[8; 65]).unwrap(), None);
    assert!(files(&d.join("tmp")).is_empty(), "a temporary file left");
}

#[test]
fn a_key_must_fit_a_file_name() {
    let d = scratch("keylen");
    let s = Store::open(&d).unwrap().0;
    assert!(s.put_value(&[], b"v").is_err());
    assert!(s.put_value(&[1; 128], b"v").is_err());
    assert_eq!(s.put_value(&[1; 127], b"v").unwrap(), Put::New);
    assert_eq!(s.get_value(&[1; 128]).unwrap(), None);
}

/// The next put of the key lands its value.
#[test]
fn a_put_whose_value_cannot_land_lands_at_the_next_put() {
    let d = scratch("putnospace");
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::NoSpace { after: 2 });
    let e = s.put_value(&KEY, &value(b"v")).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc::ENOSPC));
    assert_eq!(s.put_value(&KEY, &value(b"v")).unwrap(), Put::New);
}

#[test]
fn a_put_over_a_torn_value_that_cannot_land_lands_at_the_next_put() {
    let d = scratch("tornnospace");
    let s = Store::open(&d).unwrap().0;
    s.put_value(&KEY, &value(b"v")).unwrap();
    drop(s);
    fs::write(d.join("keys").join(hex(&KEY)), b"").unwrap();
    let s = Store::open(&d).unwrap().0;
    s.fail_next_write(Fault::NoSpace { after: 2 });
    assert!(s.put_value(&KEY, &value(b"v")).is_err());
    assert_eq!(s.put_value(&KEY, &value(b"v")).unwrap(), Put::New);
    assert_eq!(s.get_value(&KEY).unwrap(), Some(value(b"v")));
}

/// The state `drop_key` leaves when a put of the same key lands in its window: the index holds the key and its file
/// is gone. The next put lands the value, rather than skipping `land` for a held key, reading nothing and dropping
/// it, which left the key uncacheable until a restart.
#[test]
fn a_put_that_finds_its_key_held_but_its_file_gone_lands_the_value() {
    let d = scratch("heldgone");
    let s = Store::open(&d).unwrap().0;
    let v = value(b"v");
    assert_eq!(s.put_value(&KEY, &v).unwrap(), Put::New);
    fs::remove_file(d.join("keys").join(hex(&KEY))).unwrap();
    assert!(s.index().keys.contains(KEY.as_slice()), "still indexed");
    assert_eq!(s.put_value(&KEY, &v).unwrap(), Put::New);
    assert_eq!(s.get_value(&KEY).unwrap(), Some(v));
}
