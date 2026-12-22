use super::*;
use crate::tests::naming;
use std::path::Path;

fn scratch(name: &str) -> PathBuf {
    super::tests::scratch(&format!("m3-{name}"))
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn eviction_deletes_the_keys_naming_a_blob_then_the_blob_and_spares_the_rest() {
    let d = scratch("evict");
    let s = Store::open(&d).unwrap().0;
    let (a, b) = (s.save(b"blob a").unwrap(), s.save(b"blob b!").unwrap());
    s.put_value(&[1; 65], &naming(&[a])).unwrap();
    s.put_value(&[2; 65], &naming(&[a, b])).unwrap();
    s.put_value(&[3; 65], &naming(&[b])).unwrap();
    let e = s.evict(&BTreeSet::from([a])).unwrap();
    assert_eq!(
        e,
        Evicted {
            blobs: 1,
            bytes: 6,
            keys: 2
        }
    );
    assert_eq!(files(&d.join("keys")), vec![hex(&[3; 65])]);
    assert_eq!(files(&d.join("blobs")), vec![hex(&b)]);
    assert_eq!(
        (s.get_value(&[1; 65]).unwrap(), s.load(&a).unwrap()),
        (None, None)
    );
    assert!(s.get_value(&[3; 65]).unwrap().is_some());
    // twice ends the same: nothing left to evict
    assert_eq!(s.evict(&BTreeSet::from([a])).unwrap(), Evicted::default());
    // the index and a fresh start agree
    assert_eq!(Store::open(&d).unwrap().0.index(), s.index());
}

/// An eviction that fails part way (the value files cannot be listed) puts back the blobs it took out of the index
/// whose files are still the ones it took, unverified so each is hashed before it is served: the index says what the
/// directory holds again, rather than missing those blobs and their bytes until a restart.
#[test]
fn an_eviction_that_fails_part_way_puts_its_blobs_back() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("evict-fails");
    let s = Store::open(&d).unwrap().0;
    let a = s.save(b"blob a").unwrap();
    let gone = s.save(b"its file went before the eviction").unwrap();
    s.put_value(&[1; 65], &naming(&[a])).unwrap();
    fs::remove_file(d.join("blobs").join(hex(&gone))).unwrap();
    fs::set_permissions(d.join("keys"), fs::Permissions::from_mode(0o000)).unwrap();
    let r = s.evict(&BTreeSet::from([a, gone]));
    fs::set_permissions(d.join("keys"), fs::Permissions::from_mode(0o755)).unwrap();
    let e = r.unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert!(
        e.to_string().ends_with("; 1 blobs put back, unverified"),
        "the reap failed line says how many: {e}"
    );
    assert!(s.has_blob(&a), "put back");
    assert!(!s.has_blob(&gone), "a blob with no file is not put back");
    assert_eq!(s.unverified(), 1, "to be hashed before it is served");
    assert_eq!(s.load(&a).unwrap(), Some(b"blob a".to_vec()));
    assert_eq!(
        s.index(),
        Store::open(&d).unwrap().0.index(),
        "the index and a fresh start agree"
    );
}

#[test]
fn blobs_by_age_are_oldest_first() {
    let d = scratch("age");
    let s = Store::open(&d).unwrap().0;
    let old = s.save(b"zzz old").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let new = s.save(b"aaa new blob").unwrap();
    assert_eq!(s.blobs_by_age().unwrap(), vec![(old, 7), (new, 12)]);
}

/// A blob still indexed whose file is gone (deleted under the store) is left out of the ages, not an error.
#[test]
fn blobs_by_age_leave_out_a_blob_whose_file_is_gone() {
    let d = scratch("agegone");
    let s = Store::open(&d).unwrap().0;
    let (gone, kept) = (s.save(b"gone").unwrap(), s.save(b"kept").unwrap());
    fs::remove_file(d.join(BLOBS).join(hex(&gone))).unwrap();
    assert_eq!(s.blobs_by_age().unwrap(), vec![(kept, 4)]);
}

/// Only a file that is gone is left out: a blob that cannot be read otherwise fails the ages, so the reap stops.
#[test]
fn blobs_by_age_fail_on_a_blob_that_cannot_be_read() {
    let d = scratch("ageunread");
    let s = Store::open(&d).unwrap().0;
    s.save(b"held").unwrap();
    // a file where the blobs' folder was: the blob's stat answers not a folder, not not found
    fs::remove_dir_all(d.join(BLOBS)).unwrap();
    fs::write(d.join(BLOBS), b"").unwrap();
    assert!(s.blobs_by_age().is_err());
}

#[test]
fn the_reaper_picks_the_oldest_until_the_bytes_fall_to_the_mark() {
    let ids: Vec<(Id, u64)> = (1..=4u8).map(|n| ([n; 32], 10)).collect();
    let pick = |held, to| -> Vec<u8> {
        oldest_first(&ids, held, to)
            .iter()
            .map(|id| id[0])
            .collect()
    };
    assert_eq!(pick(40, 40), Vec::<u8>::new(), "at the mark: nothing");
    assert_eq!(pick(40, 25), vec![1, 2], "40 to 30 is still over 25");
    assert_eq!(pick(40, 0), vec![1, 2, 3, 4]);
}
