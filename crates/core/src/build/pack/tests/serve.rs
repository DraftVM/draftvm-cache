//! A held pack that does not end up running on the device: each way is a build, and says why.

use super::*;
use crate::apppack::{Built, Decision};
use std::os::unix::fs::PermissionsExt;
use std::time::SystemTime;

/// A hit the device refuses to install is a build, and the pack stays: the device was the trouble, not the pack.
#[test]
fn a_hit_the_device_does_not_install_falls_to_a_build_and_keeps_the_pack() {
    let rig = Rig::new("bp-install-fails");
    rig.build("a");
    rig.erase_device();
    fs::write(
        rig.sim.dir.join("install-fails"),
        "Unable to lookup\nin current state: Shutdown",
    )
    .unwrap();
    let outcome = rig.build("a");
    let said = "Unable to lookup in current state: Shutdown".to_string();
    assert_eq!(
        built(&outcome),
        (
            &Why::NotStarted {
                reason: "install_failed",
                said: said.clone()
            },
            &Packed::Held,
            &Some(Err(NotStarted {
                why: said,
                installed: None
            }))
        )
    );
    assert!(
        outcome.ok(),
        "the build passed; the pack's part says what the device did"
    );
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
    fs::remove_file(rig.sim.dir.join("install-fails")).unwrap();
    assert!(served(&rig.build("a")).installed.is_some());
    assert_eq!(rig.xcodebuilds(), 2);
    // A launch simctl refuses, and a device another build holds past the wait, are named the same way.
    fs::write(rig.sim.dir.join("launch"), "mute\n").unwrap();
    let mute = rig.build("a");
    let Why::NotStarted { reason, said } = built(&mute).0 else {
        panic!("a failed hit");
    };
    assert_eq!(
        (*reason, said.as_str()),
        ("launch_failed", "simctl launch answered no pid: launched")
    );
}

/// A pack whose facts do not read, or do not pass for the device its key names, can never be served: it is
/// forgotten and the build's product takes its place.
#[test]
fn a_pack_whose_facts_do_not_pass_is_forgotten_and_replaced() {
    for (n, (facts, said)) in [
        ("{}", "its facts do not read: missing field `bundleId` at line 1 column 2"),
        (
            r#"{"bundleId":"dev.draftvm.Shopper","platform":"iphonesimulator","xcodeBuild":"27B52","minOs":[99,0,0],"arm64":true}"#,
            "it is not for this device (min_os_above_runtime)",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let rig = Rig::new(&format!("bp-facts-{n}"));
        // A product recorded under the very key a build of this checkout asks for, with other facts.
        let (cache, req, wanted) = (rig.cache("a"), rig.request("Debug", &[]), rig.wanted());
        let (xcodebuild, plutil) = rig.tools();
        let tools = Tools {
            xcodebuild: &xcodebuild,
            plutil: &plutil,
            simctl: rig.sim.devices.simctl.clone(),
        };
        let (agent, _) = crate::build::admit(&req, &cache).unwrap();
        let asked = request::digest(&req, None, &wanted.environment, &cache.home);
        let env = cache.env("app", None);
        let admitted = (agent, asked);
        let lane = Lane::ready(&tools, &req, "app", &cache, &env, &wanted, &admitted).unwrap();
        let Decision::Miss { key, .. } = lane.packs.decide(&lane.request()) else {
            panic!("a first lookup misses");
        };
        let app = env.derived_data.join("Build/Products/Debug-iphonesimulator/Shopper.app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("Shopper"), "old").unwrap();
        build_db(&env.derived_data, &[]);
        let made = Built {
            lane: "a",
            boundary: SystemTime::now(),
            derived_data: &env.derived_data,
            cache_root: &rig.root.canonicalize().unwrap(),
            developer_dir: Path::new("/Dev"),
            facts,
        };
        let recorded = lane.packs.record(&lane.request(), &key, &app, &made).unwrap();
        assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
        rig.sim.calls();
        let outcome = rig.build("a");
        assert_eq!(
            (built(&outcome).0, built(&outcome).1),
            (
                &Why::NotStarted {
                    reason: "product_invalid",
                    said: said.into()
                },
                &Packed::Stored
            )
        );
        assert!(installed(&outcome));
        // Nothing of the bad pack reached the device: one install, the build's.
        assert_eq!(rig.sim.calls(), ["list", "install", "launch", "get_app_container"]);
        served(&rig.build("a"));
        assert_eq!(rig.xcodebuilds(), 1);
    }
}

/// A store that cannot be opened, or whose folders cannot be made, is `off (no_store)` and a build; a device record
/// that cannot be kept is the hit path's failure, a build, and the same words after it. None is an error.
#[test]
fn a_store_or_a_device_record_that_cannot_be_used_is_a_build_never_an_error() {
    for blocked in ["apps", "apps/devices", "apps/locks"] {
        let rig = Rig::new(&format!("bp-no-store-{}", blocked.replace('/', "-")));
        fs::create_dir_all(rig.root.join(blocked).parent().unwrap()).unwrap();
        fs::write(rig.root.join(blocked), "a file where a folder goes").unwrap();
        let outcome = rig.build("a");
        let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
            panic!("{blocked}: {:?}", outcome.pack);
        };
        assert_eq!(reason, "no_store", "{blocked}");
        assert!(
            detail.starts_with("the app store cannot be used: "),
            "{detail}"
        );
        assert!(outcome.ok());
        assert_eq!(rig.xcodebuilds(), 1);
    }
    let rig = Rig::new("bp-no-record");
    rig.build("a");
    // The device's lock cannot be a folder.
    fs::create_dir_all(rig.root.join(format!("apps/devices/{UDID}.lock"))).unwrap();
    let outcome = rig.build("a");
    let (Why::NotStarted { reason, said }, Packed::Held, Some(Err(after))) = built(&outcome) else {
        panic!("{:?}", outcome.pack);
    };
    assert_eq!(*reason, "device_error");
    assert!(
        said.starts_with("simctl or the device's record: "),
        "{said}"
    );
    assert_eq!((&after.why, after.installed), (said, None));
    assert!(outcome.ok());
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
}

#[test]
fn a_pack_with_a_corrupt_blob_is_a_miss_that_says_so_and_the_build_replaces_it() {
    let rig = Rig::new("bp-corrupt");
    rig.build("a");
    let binary = thin(ARM64_LE);
    let blob = fs::read_dir(rig.root.join("apps/v1/blobs"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| fs::read(p).unwrap() == binary)
        .expect("the product's executable is a blob");
    fs::set_permissions(&blob, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&blob, "flipped").unwrap();
    let outcome = rig.build("a");
    let (Why::Missed(Miss::PackCorrupt { blob: named, .. }), Packed::Stored, _) = built(&outcome)
    else {
        panic!("not a corrupt pack's miss: {:?}", outcome.pack);
    };
    assert_eq!(Some(named.as_str()), blob.file_name().unwrap().to_str());
    let log = rig.log("a");
    // Every line of ours but where the time went before and after xcodebuild (`times.rs`, `keep.rs`).
    let timed = [
        "draftvm: before xcodebuild: ",
        "draftvm: after xcodebuild: ",
    ];
    let ours = |l: &&str| l.starts_with("draftvm: ") && !timed.iter().any(|t| l.starts_with(t));
    let dropped: Vec<&str> = log.lines().filter(ours).collect();
    assert_eq!(dropped.len(), 1, "{log}");
    assert!(dropped[0].contains(named.as_str()), "{log}");
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 2);
}
