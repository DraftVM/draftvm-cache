//! The wiring's outcomes that had no test of their own: a device another build holds, a lookup that is off for the
//! checkout's own reason with a valid device, and the runner's refusals of an xcconfig and of `/tmp/envfile`, the
//! user's own envfile, beside which no app is served or stored.

use super::*;
use crate::apppack::device::simctl::Limits;
use crate::apppack::flight;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::time::Duration;

/// A hit whose device another build holds for its whole turn is a build with `device_busy`, the pack kept; the
/// build's product is not started either, for the same reason, and nothing ran on the device.
#[test]
fn a_device_another_build_holds_is_device_busy_and_a_build() {
    let rig = Rig::new("bp-busy");
    rig.build("a");
    let lock = rig.root.join(format!("apps/devices/{UDID}.lock"));
    let turn = flight::lock(&lock, Duration::ZERO).unwrap().unwrap();
    rig.sim.calls();
    // No wait for a turn: the holder keeps the device past it.
    let at_once = Limits {
        install: Duration::ZERO,
        launch: Duration::ZERO,
        slack: Duration::ZERO,
        ..rig.sim.devices.simctl.limits
    };
    let outcome = rig.run_limited(
        "a",
        &rig.request("Debug", &[]),
        &rig.wanted(),
        |_| {},
        at_once,
    );
    let busy = "another build held the device".to_string();
    assert_eq!(
        built(&outcome),
        (
            &Why::NotStarted {
                reason: "device_busy",
                said: busy.clone()
            },
            &Packed::Held,
            &Some(Err(NotStarted {
                why: busy,
                installed: None
            }))
        )
    );
    assert_eq!(outcome.to_json()["pack"]["reason"], "device_busy");
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
    assert_eq!(
        rig.sim.calls(),
        ["list"],
        "only the listing reached the device"
    );
    drop(turn);
}

/// A checkout the recipe cannot key (a React Native lockfile with no install marker beside it) or whose inputs the
/// key cannot hold (a link that leads nowhere): `off` with the lookup's reason and words, the build runs, nothing is
/// stored or started, though the device is valid.
#[test]
fn a_checkout_with_no_key_is_off_with_its_reason_and_a_build_with_a_valid_device() {
    let rig = Rig::new("bp-no-key");
    fs::remove_file(rig.repo.dir.join("node_modules/.package-lock.json")).unwrap();
    let outcome = rig.build("a");
    let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
        panic!("not off: {:?}", outcome.pack);
    };
    assert_eq!((reason.as_str(), outcome.ok()), ("no_recipe", true));
    assert!(!detail.is_empty());
    rig.repo
        .write("node_modules/.package-lock.json", "installed");
    symlink(
        "/nonexistent-draftvm-target",
        rig.repo.dir.join("ios/dangling"),
    )
    .unwrap();
    rig.repo.commit();
    let outcome = rig.build("a");
    let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
        panic!("not off: {:?}", outcome.pack);
    };
    assert_eq!(reason, "no_manifest");
    assert!(detail.contains("ios/dangling"), "{detail}");
    assert_eq!(
        (rig.xcodebuilds(), rig.keys(), rig.installs()),
        (2, 0, "0".into())
    );
}

/// The runner's own refusals before xcodebuild runs: an xcconfig Xcode would fail, and anything at the path
/// react-native-config reads before `ENVFILE`. The pack is off for the runner's reason, nothing runs, nothing is
/// asked of the device.
#[test]
fn the_runners_refusals_are_off_for_its_reason_and_ask_nothing_of_the_device() {
    let rig = Rig::new("bp-refusals");
    rig.repo.write("ios/bad.xcconfig", "FOO = 1\nthis is bad\n");
    let bad = rig.request("Debug", &["-xcconfig", "bad.xcconfig"]);
    let outcome = rig.run("a", &bad, &rig.wanted());
    let (Why::Off { reason, .. }, Packed::Failed, None) = built(&outcome) else {
        panic!("not refused: {:?}", outcome.pack);
    };
    assert_eq!(reason, "xcconfig_refused");
    fs::create_dir_all(&rig.root).unwrap();
    symlink(rig.root.join("nothing"), rig.root.join("envfile")).unwrap();
    let outcome = rig.build("a");
    let (Why::Off { reason, .. }, Packed::Failed, None) = built(&outcome) else {
        panic!("not refused: {:?}", outcome.pack);
    };
    assert_eq!(reason, "envfile_refused");
    assert_eq!(rig.xcodebuilds(), 0);
    assert!(rig.sim.calls().is_empty(), "the device was asked");
}

/// The user's own envfile, written by the build itself: the build passes and its app is not stored. While the file is
/// there nothing is looked up. Once it is gone the same miss stores, so the file is what kept the app out.
#[test]
fn an_envfile_of_ones_own_passes_the_build_and_neither_stores_nor_serves_an_app() {
    let rig = Rig::new("bp-envfile-during");
    let (envfile, plant) = (rig.root.join("envfile"), rig.bin.join("xcb-plant"));
    fs::write(&plant, envfile.display().to_string()).unwrap();
    let during = rig.build("a");
    assert!(envfile.exists(), "the fake planted nothing");
    let (Why::Missed(Miss::NoPack), Packed::Not(why), None) = built(&during) else {
        panic!("{}", pack_line(&during.pack, 0));
    };
    assert!(why.contains("envfile"), "{why}");
    assert!(during.ok());
    assert_eq!((rig.xcodebuilds(), rig.keys()), (1, 0));
    fs::remove_file(&plant).unwrap();
    fs::remove_file(&envfile).unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
    // A stored app of the same inputs is not served beside the file: it may have been built from another env file.
    fs::write(&envfile, ".env.staging\n").unwrap();
    let beside = rig.build("a");
    let (Why::Off { reason, .. }, Packed::Unkeyed, None) = built(&beside) else {
        panic!("{}", pack_line(&beside.pack, 0));
    };
    assert_eq!(reason, "envfile");
    assert!(beside.ok());
    assert_eq!((rig.xcodebuilds(), rig.keys()), (3, 1));
}

/// A store this user cannot trust (a folder of it writable by others, or a link) is `off (store_untrusted)` and a
/// build: nothing of it is read, served or written; made private again, it serves.
#[test]
fn an_untrusted_store_is_off_and_a_build_and_nothing_of_it_is_read() {
    let rig = Rig::new("bp-untrusted");
    rig.build("a");
    let blobs = rig.root.join("apps/v1/blobs");
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o777)).unwrap();
    let outcome = rig.build("a");
    let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
        panic!("{}", pack_line(&outcome.pack, 0));
    };
    assert_eq!(reason, "store_untrusted");
    assert_eq!(
        detail,
        &format!(
            "{} is writable by its group or others, so the app store is not trusted",
            blobs.display()
        )
    );
    assert!(outcome.ok());
    assert_eq!(rig.xcodebuilds(), 2);
    fs::set_permissions(&blobs, fs::Permissions::from_mode(0o700)).unwrap();
    served(&rig.build("a"));
}
