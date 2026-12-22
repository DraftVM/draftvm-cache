//! The store's budget (`Budget`): `--store-bytes`, else 40% of the volume shared by the stores under the cache root,
//! a store being a folder a service opened.

use super::*;

/// A store as its service's start makes it (`Store::open`).
fn served(root: &Path, xcode_build: &str) {
    drop(Store::open(&store_dir(root, xcode_build)).unwrap());
}

/// `--store-bytes` is the budget and the volume is not read; without it, 40% of the volume, shared evenly among the
/// stores under the cache root, so a Gradle store beside an Xcode build's makes each 20% and three stores 40% between
/// them, counted again at each pass; a file there is no store.
#[test]
fn the_store_budget_is_the_flag_else_two_fifths_of_the_volume_shared_by_the_stores() {
    let root = std::env::temp_dir().join(format!("dvw-budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    served(&root, "27B52");
    let given = Budget::new(Some(7), &root, || panic!("the volume was read")).unwrap();
    assert_eq!(given.bytes().unwrap(), 7);
    let shared = Budget::new(None, &root, || Ok(1_000_000)).unwrap();
    assert_eq!(shared.bytes().unwrap(), 400_000, "one store: all of it");
    std::fs::write(stores_dir(&root).join(".DS_Store"), b"").unwrap();
    served(&root, GRADLE_STORE);
    assert_eq!(shared.bytes().unwrap(), 200_000, "Gradle's beside it");
    served(&root, "27C10");
    assert_eq!(shared.bytes().unwrap(), 133_333, "and a second Xcode's");
    assert_eq!(given.bytes().unwrap(), 7, "the flag is the flag");
    for xb in ["27B52", GRADLE_STORE, "27C10"] {
        std::fs::remove_dir_all(store_dir(&root, xb)).unwrap();
    }
    assert_eq!(
        shared.bytes().unwrap(),
        400_000,
        "none left: counted as one"
    );
    std::fs::remove_dir_all(stores_dir(&root)).unwrap();
    assert!(
        shared.bytes().is_err(),
        "no store/ to count: the pass fails"
    );
    assert!(Budget::new(None, &root, || Err(io::Error::other("no volume"))).is_err());
    let _ = std::fs::remove_dir_all(&root);
}
