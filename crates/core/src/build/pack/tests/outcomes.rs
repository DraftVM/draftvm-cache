//! The wiring's outcomes that had no test of their own: a device another build holds, a lookup that is off for the
//! checkout's own reason with a valid device, and the runner's refusals of an xcconfig and of `/tmp/envfile`, the
//! envfile's.

use super::after_launch::wait_for;
use super::*;
use crate::apppack::device::simctl::Limits;
use crate::apppack::flight;
use crate::build::tree;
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
    std::os::unix::fs::symlink("/nonexistent", rig.root.join("envfile")).unwrap();
    let outcome = rig.build("a");
    let (Why::Off { reason, .. }, Packed::Failed, None) = built(&outcome) else {
        panic!("not refused: {:?}", outcome.pack);
    };
    assert_eq!(reason, "envfile_refused");
    assert_eq!(rig.xcodebuilds(), 0);
    assert!(rig.sim.calls().is_empty(), "the device was asked");
}

/// The build user's own `/tmp/envfile` chooses the env file and is in no key: a build that ran beside one goes on the
/// device and is never a pack, so an app built with env A is never served to a build with env B, nor with none. The
/// file comes from a pre-action first (the fake's `xcb-plant`), then lies there, then names another env.
#[test]
fn a_build_beside_its_users_envfile_starts_and_is_never_a_pack() {
    let rig = Rig::new("bp-envfile-own");
    let (envfile, plant) = (rig.root.join("envfile"), rig.bin.join("xcb-plant"));
    fs::write(&plant, envfile.display().to_string()).unwrap();
    for (builds, env) in [(1, None), (2, Some(".env.a\n")), (3, Some(".env.b\n"))] {
        if let Some(env) = env {
            let _ = fs::remove_file(&plant);
            fs::write(&envfile, env).unwrap();
        }
        let outcome = rig.build("a");
        let (Why::Missed(Miss::NoPack), Packed::Not(why), Some(Ok(_))) = built(&outcome) else {
            panic!("{env:?}: {:?}", outcome.pack);
        };
        assert_eq!(why, super::super::keep::ENVFILE_READ);
        assert!(outcome.ok() && envfile.exists());
        assert_eq!((rig.xcodebuilds(), rig.keys()), (builds, 0), "{env:?}");
    }
    fs::remove_file(&envfile).unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    served(&rig.build("a"));
    // The pack of the build with no such file is not this one's.
    fs::write(&envfile, ".env.a\n").unwrap();
    assert_eq!(built(&rig.build("a")).0, &Why::Missed(Miss::NoPack));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (5, 1));
}

/// The same when the file goes while the build waits for its tree: xcodebuild ran with none, but the build was asked for
/// beside one, and a pack kept for that request would be served to a build of any other file.
#[test]
fn a_file_that_goes_before_xcodebuild_runs_leaves_no_pack_for_another() {
    let rig = Rig::new("bp-envfile-goes");
    let envfile = rig.root.join("envfile");
    let derived = rig.cache("a").env("app", None).derived_data;
    fs::create_dir_all(&derived).unwrap();
    fs::write(&envfile, ".env.a\n").unwrap();
    let held = tree::lock(&derived, Duration::ZERO, false).unwrap();
    let outcome = std::thread::scope(|s| {
        let build = s.spawn(|| rig.build("a"));
        // Lane::ready opens the store only after admission has inspected envfile; the tree stays locked until drop(held).
        wait_for(&rig.root.join("apps/v1/keys"), "past admission");
        fs::remove_file(&envfile).unwrap();
        drop(held);
        build.join().unwrap()
    });
    assert!(outcome.ok());
    assert_eq!((rig.xcodebuilds(), rig.keys()), (1, 0));
    fs::write(&envfile, ".env.b\n").unwrap();
    assert_eq!(built(&rig.build("a")).0, &Why::Missed(Miss::NoPack));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 0));
}

/// A project with no `Package.resolved`: Xcode chooses its packages' versions, which no key holds, so the app is no pack
/// and no later build without the file is served one; with the file committed it is packed as ever.
#[test]
fn an_app_whose_package_versions_xcode_chose_is_never_a_pack() {
    let rig = Rig::new("bp-unpinned");
    let swiftpm = rig
        .repo
        .dir
        .join("ios/App.xcodeproj/project.xcworkspace/xcshareddata/swiftpm");
    let file = swiftpm.join("Package.resolved");
    fs::create_dir_all(&swiftpm).unwrap();
    fs::write(rig.bin.join("xcb-plant"), file.display().to_string()).unwrap();
    for builds in [1, 2] {
        let outcome = rig.build("a");
        let (Why::Missed(_), Packed::Not(why), Some(Ok(_))) = built(&outcome) else {
            panic!("build {builds}: {:?}", outcome.pack);
        };
        assert_eq!(why, super::super::keep::UNPINNED);
        assert_eq!((rig.xcodebuilds(), rig.keys()), (builds, 0));
        fs::remove_file(&file).unwrap();
    }
    fs::remove_file(rig.bin.join("xcb-plant")).unwrap();
    fs::write(&file, "{}\n").unwrap();
    rig.repo.commit();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    served(&rig.build("a"));
}

/// Another user's file is waited for before the build is judged, for `envfile_wait`: gone by then, the build is taken,
/// with a line for its log; still there, it is refused.
#[tokio::test]
async fn another_users_envfile_is_waited_for_before_the_build_is_judged() {
    let rig = Rig::new("bp-envfile-wait");
    fs::create_dir_all(&rig.root).unwrap();
    let envfile = rig.root.join("envfile");
    let mut cache = rig.cache("a");
    cache.uid += 1;
    let (req, mut wanted) = (rig.request("Debug", &[]), rig.wanted());
    fs::write(&envfile, ".env.a\n").unwrap();
    let (waited, refused) = super::super::request::admitted(&req, &cache, &wanted).await;
    assert_eq!(waited, None, "no wait, so no line of one");
    assert_eq!(refused.unwrap_err().0, "envfile_refused");
    wanted.envfile_wait = Duration::from_secs(60);
    let gone = envfile.clone();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        fs::remove_file(gone).unwrap();
    });
    let (waited, taken) = super::super::request::admitted(&req, &cache, &wanted).await;
    assert!(waited.unwrap().contains(" was another user's: waited "));
    assert!(taken.is_ok());
    other.join().unwrap();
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
