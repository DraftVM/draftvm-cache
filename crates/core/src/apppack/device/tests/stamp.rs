//! A bundle's files stamped before `simctl install`, which over an installed app keeps its copy of a file whose size
//! and whole-second modification time equal the new one's: the night of 2026-11-15 left one lane's debug dylib under
//! another lane's frameworks on a device whose record named the second lane's product.
use super::*;
use std::os::unix::fs::PermissionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

/// A whole second, and two times inside it.
const SECOND: u64 = 1_794_816_602;

fn at_ms(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(SECOND) + Duration::from_millis(ms)
}

/// A bundle at `top/<name>/Shopper.app`: a debug dylib holding `code`, written at `dylib_ms` into `SECOND`, and a
/// framework the same in every bundle, bytes and time.
fn bundle(top: &Path, name: &str, code: &str, dylib_ms: u64) -> PathBuf {
    let app = top.join(name).join("Shopper.app");
    fs::create_dir_all(app.join("Frameworks/F.framework")).unwrap();
    let files = [
        ("Shopper.debug.dylib", code, at_ms(dylib_ms)),
        ("Frameworks/F.framework/F", "framework", at_ms(1)),
    ];
    for (rel, bytes, at) in files {
        fs::write(app.join(rel), bytes).unwrap();
        fs::File::open(app.join(rel))
            .unwrap()
            .set_modified(at)
            .unwrap();
    }
    app
}

fn installed(f: &Fake, rel: &str) -> PathBuf {
    PathBuf::from(f.state("container")).join(rel)
}

/// Two products whose debug dylibs have one size and were written in one second, installed one after the other on
/// one device: the device holds the second's dylib, as its record says.
#[test]
fn a_changed_file_of_the_older_ones_size_and_second_reaches_the_device() {
    let f = fake("device-stamp-second");
    let top = crate::tests::scratch("device-stamp-second-bundles");
    let first = bundle(&top, "a", "code-of-a", 7);
    let second = bundle(&top, "b", "code-of-b", 826);
    f.start("pa", first.to_str().unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(installed(&f, "Shopper.debug.dylib")).unwrap(),
        "code-of-a"
    );
    assert!(f
        .start("pb", second.to_str().unwrap())
        .unwrap()
        .installed
        .is_some());
    assert_eq!(f.record().product, "pb");
    assert_eq!(
        fs::read_to_string(installed(&f, "Shopper.debug.dylib")).unwrap(),
        "code-of-b"
    );
}

/// A file the same in both products gets the same stamp in each, which lets an install over the other keep its copy;
/// a changed one gets another second.
#[test]
fn a_file_the_same_in_two_products_gets_one_stamp_and_a_changed_one_another() {
    let f = fake("device-stamp-kept");
    let top = crate::tests::scratch("device-stamp-kept-bundles");
    let modified = |p: PathBuf| fs::metadata(p).unwrap().modified().unwrap();
    f.start("pa", bundle(&top, "a", "code-of-a", 7).to_str().unwrap())
        .unwrap();
    let (framework, dylib) = (
        modified(installed(&f, "Frameworks/F.framework/F")),
        modified(installed(&f, "Shopper.debug.dylib")),
    );
    f.start("pb", bundle(&top, "b", "code-of-b", 826).to_str().unwrap())
        .unwrap();
    assert_eq!(
        modified(installed(&f, "Frameworks/F.framework/F")),
        framework
    );
    let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap().as_secs();
    let stamped = secs(modified(installed(&f, "Shopper.debug.dylib")));
    assert_ne!(stamped, secs(dylib));
    // A stamp is a second of the 2^28 after 2001-01-01, never a time a build writes.
    assert!(
        (978_307_200..978_307_200 + (1 << 28)).contains(&stamped),
        "{stamped}"
    );
}

/// A bundle that cannot be stamped is a failed install, never one that may keep the device's older files.
#[test]
fn a_bundle_that_cannot_be_read_to_stamp_is_a_failed_install() {
    let f = fake("device-stamp-unreadable");
    let top = crate::tests::scratch("device-stamp-unreadable-bundle");
    let app = bundle(&top, "a", "code-of-a", 7);
    fs::set_permissions(&app, fs::Permissions::from_mode(0o000)).unwrap();
    let got = f.start("pa", app.to_str().unwrap());
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    match got {
        Err(Failed::Install(why)) => {
            assert!(
                why.starts_with("the app's bundle could not be stamped: "),
                "{why}"
            )
        }
        other => panic!("installed an unstamped bundle: {other:?}"),
    }
    assert_eq!(f.state("installs"), "0");
}

/// Two dylibs of one size written at the same instant with other bytes (a copy that kept its time, two lanes' links
/// in one tick): their stamps come from their bytes, so the device holds the second's.
#[test]
fn a_changed_file_of_the_older_ones_size_and_time_reaches_the_device() {
    let f = fake("device-stamp-same-time");
    let top = crate::tests::scratch("device-stamp-same-time-bundles");
    f.start("pa", bundle(&top, "a", "code-of-a", 7).to_str().unwrap())
        .unwrap();
    f.start("pb", bundle(&top, "b", "code-of-b", 7).to_str().unwrap())
        .unwrap();
    assert_eq!(
        fs::read_to_string(installed(&f, "Shopper.debug.dylib")).unwrap(),
        "code-of-b"
    );
}

/// What the caller says each file hashes to (a pack's entries, what `land` read of a build's product) is what the
/// stamp is drawn from, never hashed again: the stamp is the given hash's second of the 2^28 after 2001-01-01.
#[test]
fn the_stamp_is_drawn_from_the_hashes_the_caller_knows() {
    let f = fake("device-stamp-known");
    let top = crate::tests::scratch("device-stamp-known-bundles");
    let secs = |p: PathBuf| {
        let at = fs::metadata(p).unwrap().modified().unwrap();
        at.duration_since(UNIX_EPOCH).unwrap().as_secs()
    };
    for (product, said) in [("pa", "ab".repeat(32)), ("pb", "0f".repeat(32))] {
        let app = bundle(&top, product, "code", 7);
        let hashes = Hashes(
            [("Shopper.debug.dylib".to_string(), said.clone())]
                .into_iter()
                .collect(),
        );
        let made = |_: &Path| Ok(app.clone());
        f.devices
            .start_hashed(
                &f.udid(),
                Some(product),
                Some(&hashes),
                BUNDLE,
                &made,
                &|| {},
            )
            .unwrap()
            .unwrap();
        let drawn = u64::from_str_radix(&said[..16], 16).unwrap() % (1 << 28);
        assert_eq!(
            secs(installed(&f, "Shopper.debug.dylib")),
            978_307_200 + drawn
        );
    }
}
