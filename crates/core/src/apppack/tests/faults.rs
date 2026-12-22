//! What goes wrong around a pack: a corrupt or missing blob, a torn record, a learned input that moved, two records
//! of one key, an edit during the build, a product or a tree the store does not keep, a store that cannot be written.
//! Each ends in a miss or nothing stored, never a wrong hit, and the next build converges.

use super::*;
use crate::apppack::testrepo::name;
use std::time::Duration;

pub(super) fn blobs(rig: &Rig) -> Vec<PathBuf> {
    let mut blobs = crate::store::entries(&rig.packs.dir().join("blobs")).expect("blobs/");
    blobs.sort();
    blobs
}

/// What a record that stores nothing, or finds its key held, leaves: its product's files land before its checks, so
/// they are blobs no record names, which the reaper leaves alone while young and takes once past its grace; then the
/// store holds the blobs it held `before`.
pub(super) fn landed_and_reaped_after_the_grace(rig: &Rig, before: &[PathBuf]) {
    let landed = blobs(rig);
    assert!(landed.len() > before.len(), "nothing landed: {landed:?}");
    let reap = |at| {
        rig.packs
            .store
            .reap(u64::MAX, at, super::tamper::GRACE)
            .expect("reaped")
    };
    reap(SystemTime::now());
    assert_eq!(blobs(rig), landed, "a young blob was reaped");
    reap(SystemTime::now() + 2 * super::tamper::GRACE);
    assert_eq!(blobs(rig), before);
}

/// The blob holding these bytes.
fn blob_of(rig: &Rig, body: &str) -> PathBuf {
    blobs(rig)
        .into_iter()
        .find(|b| fs::read(b).is_ok_and(|bytes| bytes == body.as_bytes()))
        .expect("the blob")
}

fn spoil(blob: &Path, body: &str) {
    fs::set_permissions(blob, fs::Permissions::from_mode(0o644)).expect("writable");
    fs::write(blob, body).expect("the corruption");
}

fn lane(miss: &Miss) -> Option<&str> {
    match miss {
        Miss::NoPack => None,
        Miss::InputsChanged { since, .. }
        | Miss::LearnedChanged { since, .. }
        | Miss::PackCorrupt { since, .. } => Some(since.lane.as_str()),
    }
}

#[test]
fn a_corrupt_blob_makes_its_key_miss() {
    let rig = Rig::new("ap-corrupt");
    let key = rig.build();
    let blob = blob_of(&rig, "binary 1");
    spoil(&blob, "binary X");
    let (same, miss, dropped) = rig.missed();
    assert_eq!((&same, lane(&miss)), (&key, Some("lane-1")));
    // The miss names the blob, and the lookup says which record went with it.
    assert!(
        matches!(&miss, Miss::PackCorrupt { blob: bad, .. } if *bad == name(&blob)),
        "{miss:?}"
    );
    let line = format!(
        "pack {key} dropped: it names blob {}, which failed its hash or is gone",
        name(&blob)
    );
    assert_eq!(dropped, [line]);
    // The blob is gone with every record naming it, so the next lookup is a plain miss and the next build lands.
    assert!(!blob.exists() && rig.keys().is_empty());
    assert_eq!(rig.missed().1, Miss::NoPack);
    assert_eq!(rig.build(), key);
    assert_eq!(rig.hit().key, key);
}

#[test]
fn a_blob_that_went_missing_or_was_cut_short_is_a_miss_too() {
    let rig = Rig::new("ap-missing");
    rig.build();
    fs::remove_file(blob_of(&rig, "plist")).expect("delete");
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
    rig.build();
    spoil(&blob_of(&rig, "x"), "");
    assert_eq!(rig.missed().1.as_str(), "pack_corrupt");
}

#[test]
fn a_pack_whose_installed_list_is_corrupt_is_a_miss_naming_it() {
    let rig = Rig::new("ap-installed-list");
    rig.repo.write("node_modules/foo/ios/Foo.m", "v1");
    build_db(&rig.derived, &[rig.node("node_modules/foo/ios/Foo.m")]);
    rig.build();
    let list = blobs(&rig)
        .into_iter()
        .find(|b| fs::read(b).is_ok_and(|x| x.ends_with(b"\tnode_modules/foo/ios/Foo.m\n")));
    let list = list.expect("the installed list");
    spoil(&list, "2\t0\t0\tnode_modules/foo/ios/Foo.m\n");
    let (_, miss, dropped) = rig.missed();
    assert!(
        matches!(&miss, Miss::PackCorrupt { blob, .. } if *blob == name(&list)),
        "{miss:?}"
    );
    assert_eq!(dropped.len(), 1);
}

#[test]
fn a_torn_record_is_a_miss_and_the_next_build_s_record_takes_its_place() {
    let rig = Rig::new("ap-torn");
    let key = rig.build();
    let file = rig.packs.dir().join("keys").join(key.as_str());
    let whole = fs::read(&file).expect("the record");
    fs::remove_file(&file).expect("delete");
    fs::write(&file, &whole[..whole.len() - 7]).expect("the torn record");
    let (_, miss, dropped) = rig.missed();
    assert_eq!(
        (miss, dropped),
        (
            Miss::NoPack,
            vec![format!("pack {key} dropped: its record does not read back")]
        )
    );
    assert!(rig.keys().is_empty());
    assert_eq!(rig.build(), key);
}

#[test]
fn a_pack_whose_input_list_is_corrupt_is_dropped_and_names_no_change() {
    let rig = Rig::new("ap-inputs");
    let key = rig.build();
    let list = blobs(&rig)
        .into_iter()
        .find(|b| fs::read(b).is_ok_and(|bytes| bytes.starts_with(b"0\t")));
    let list = list.expect("the input list");
    spoil(&list, "0\tid\tios/Podfile\n");
    rig.repo.write("ios/Podfile", "pod 2");
    let (_, miss, dropped) = rig.missed();
    let line = format!(
        "pack {key} dropped: it names blob {}, which failed its hash or is gone",
        name(&list)
    );
    assert_eq!((miss, dropped), (Miss::NoPack, vec![line]));
    assert!(!list.exists() && rig.keys().is_empty());
}

#[test]
fn a_changed_learned_input_misses() {
    let rig = Rig::new("ap-learned");
    let tool = rig.root.parent().expect("the top").join("tools/ccache");
    fs::create_dir_all(tool.parent().expect("a parent")).expect("the folder");
    fs::write(&tool, "bin").expect("the tool");
    build_db(
        &rig.derived,
        &[
            rig.node("config/build.yml"),   // tracked, named by no rule
            rig.node("ios/Podfile"),        // rule 1's
            format!("N{}", tool.display()), // outside the checkout
            format!("N{}", rig.derived.join("Build/x.o").display()),
        ],
    );
    let key = rig.build();
    assert_eq!(rig.hit().key, key);
    // A file outside the recipe's folders that the build read: the same key, and no hit.
    rig.repo.write("config/build.yml", "flags: 2\n");
    let (same, miss, _) = rig.missed();
    let Miss::LearnedChanged { changed, since } = miss else {
        panic!("not a learned miss: {miss:?}");
    };
    assert_eq!(
        (same, changed.names, since.lane.as_str()),
        (key.clone(), vec!["config/build.yml".to_string()], "lane-1")
    );
    // The build that follows stores its product in the old pack's place: the old one can never be served here
    // again, and kept it would make every later build of these inputs a miss.
    rig.product("binary 2");
    let fresh = rig.record(&key);
    assert!(matches!(fresh, Recorded::Stored), "{fresh:?}");
    assert_eq!(rig.served()["App"], "file 755 binary 2");
    // The file back as the first build read it: that product is gone, so this is a miss, never the second product.
    rig.repo.write("config/build.yml", "flags: 1\n");
    assert_eq!(rig.missed().1.as_str(), "learned_changed");
    rig.repo.write("config/build.yml", "flags: 2\n");
    assert_eq!(rig.hit().key, key);
    // A learned input outside the workspace that is missing on this Mac: a miss naming the path.
    fs::remove_file(&tool).expect("delete");
    let (_, Miss::LearnedChanged { changed, .. }, _) = rig.missed() else {
        panic!("not a learned miss");
    };
    assert_eq!(changed.names, [tool.display().to_string()]);
}

#[test]
fn a_hit_marks_the_pack_used_so_the_reaper_takes_another_first() {
    let rig = Rig::new("ap-touch");
    let key = rig.build();
    let file = rig.packs.dir().join("keys").join(key.as_str());
    let long_ago = SystemTime::now() - Duration::from_secs(86_400);
    set_modified(&file, long_ago);
    rig.hit();
    let used = fs::metadata(&file)
        .and_then(|m| m.modified())
        .expect("the record's time");
    assert!(used.elapsed().expect("not in the future") < Duration::from_secs(3600));
    // A miss touches nothing.
    set_modified(&file, long_ago);
    rig.repo.write("ios/Podfile", "pod 2");
    rig.miss();
    assert_eq!(
        fs::metadata(&file)
            .and_then(|m| m.modified())
            .expect("the record's time"),
        long_ago
    );
}
