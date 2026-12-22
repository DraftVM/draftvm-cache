//! Which device a pack is served to, and what a hit stopped in the middle of its install leaves for the next build.

use super::*;
use crate::apppack::device::tests::LISTING;
use std::path::PathBuf;

/// The listing's second device, an iPad on another runtime.
const IPAD: &str = "66AB0754-587C-4FEF-9A9B-0EA6F651748D";

/// The device's type and runtime are in the key: a pack built for one device is never served to another, and each
/// device's own pack is served to it.
#[test]
fn a_pack_is_served_only_to_a_device_of_its_type_and_runtime() {
    let rig = Rig::new("bp-devices");
    let booted = LISTING.replace("\"state\" : \"Shutdown\"", "\"state\" : \"Booted\"");
    fs::write(rig.sim.dir.join("listing"), booted).unwrap();
    fs::write(rig.sim.dir.join("udids"), format!("{UDID}\n{IPAD}\n")).unwrap();
    let mut ipad = rig.wanted();
    ipad.device = Some(IPAD.parse().unwrap());
    let req = rig.request("Debug", &[]);
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    let other = rig.run("a", &req, &ipad);
    assert!(
        other.build.is_some(),
        "served the iPhone's pack to the iPad: {:?}",
        other.pack
    );
    assert_eq!(built(&other).0, &Why::Missed(Miss::NoPack));
    served(&rig.run("a", &req, &ipad));
    served(&rig.build("a"));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 2));
}

/// What a hit killed in its install leaves: its bundle half made in the staging folder, the device's record of the
/// install before, and on the device either that install or this one, finished by the orphaned `simctl` (a new
/// container, which no record names). The next build trusts none of it: it installs the pack's own bytes again and
/// leaves no staging folder.
#[test]
fn a_hit_killed_in_its_install_leaves_nothing_the_next_build_trusts() {
    let rig = Rig::new("bp-killed-install");
    rig.build("a");
    let staging = rig.root.join(format!("apps/devices/{UDID}.staging"));
    fs::create_dir_all(staging.join("Shopper.app")).unwrap();
    fs::write(staging.join("Shopper.app/Shopper"), "half").unwrap();
    let udid = UDID.parse().unwrap();
    let simctl = &rig.sim.devices.simctl;
    simctl
        .install(&udid, &staging.join("Shopper.app"), None)
        .unwrap()
        .unwrap();
    rig.sim.calls();
    let hit = rig.build("b");
    assert!(served(&hit).installed.is_some(), "the record was trusted");
    assert_eq!(
        rig.sim.calls(),
        [
            "list",
            "get_app_container",
            "install",
            "launch",
            "get_app_container"
        ]
    );
    assert!(!staging.exists(), "the staging folder is left");
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    assert_eq!(
        fs::read(Path::new(container.trim()).join("Shopper")).unwrap(),
        thin(ARM64_LE),
        "the device holds the half bundle"
    );
    // Once installed whole, the record holds again: the build after it only relaunches.
    assert_eq!(served(&rig.build("b")).installed, None);
}

/// One build's `simctl` calls and its xcodebuild never run at once (the build's slot, `child::BUILD`, holds one of
/// them, so a stop reaches whichever runs): through a miss, a crashed hit and its build, and `--build always`.
#[test]
fn a_builds_simctl_calls_never_run_beside_its_xcodebuild() {
    let rig = Rig::new("bp-no-overlap");
    rig.build("a");
    fs::write(rig.sim.dir.join("launch"), "crashes\n").unwrap();
    rig.build("a");
    fs::write(rig.sim.dir.join("launch"), "runs\n").unwrap();
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    rig.run("a", &rig.request("Debug", &[]), &always);
    assert_eq!(rig.xcodebuilds(), 3);
    assert!(rig.sim.calls().contains(&"launch".to_string()));
    let beside = fs::read_to_string(rig.sim.dir.join("overlaps")).unwrap_or_default();
    assert!(beside.is_empty(), "simctl ran beside xcodebuild: {beside}");
}

/// What killed builds left in `apps/` (a key's lock file, a device's lock file, staging folder and record's temp file,
/// for keys and devices that are gone) is removed by the next build that records, each under its own lock; what a
/// running build holds stays, held.
#[test]
fn what_killed_builds_left_is_removed_and_what_a_build_holds_stays() {
    let rig = Rig::new("bp-leftovers");
    rig.build("a");
    let apps = rig.root.join("apps");
    let gone = "11111111-2222-3333-4444-555555555555";
    fs::write(apps.join("locks/deadbeef.lock"), "").unwrap();
    fs::write(apps.join(format!("devices/{gone}.lock")), "").unwrap();
    fs::write(apps.join(format!("devices/{gone}.tmp")), "{").unwrap();
    let half = apps.join(format!("devices/{gone}.staging/Shopper.app"));
    fs::create_dir_all(&half).unwrap();
    fs::write(half.join("Shopper"), vec![0u8; 1 << 20]).unwrap();
    // Held by builds still running: a key's flight, and a device's turn with its bundle in staging.
    let busy = "22222222-3333-4444-5555-666666666666";
    let flight = crate::apppack::flight::enter(&apps.join("locks"), "cafe", Duration::ZERO)
        .unwrap()
        .unwrap();
    let turn =
        crate::apppack::flight::lock(&apps.join(format!("devices/{busy}.lock")), Duration::ZERO)
            .unwrap()
            .unwrap();
    fs::create_dir_all(apps.join(format!("devices/{busy}.staging/Shopper.app"))).unwrap();
    rig.repo.write("ios/Podfile", "pod 'Other'");
    rig.build("a");
    let left: Vec<String> = ["locks", "devices"]
        .iter()
        .flat_map(|d| fs::read_dir(apps.join(d)).unwrap().flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !left
            .iter()
            .any(|n| n.contains("deadbeef") || n.contains(gone)),
        "left for good: {left:?}"
    );
    for held in [
        "cafe.lock".to_string(),
        format!("{busy}.lock"),
        format!("{busy}.staging"),
    ] {
        assert!(
            left.contains(&held),
            "{held} of a running build was removed: {left:?}"
        );
    }
    assert!(
        rig.log("a")
            .contains("draftvm: removed 4 things killed builds left in"),
        "{}",
        rig.log("a")
    );
    drop((flight, turn));
}

/// A file inside the installed app changed (another tool, a hand edit) keeps the container's path and its folder's
/// inode: the record holds what the folder held at the install too, so the next hit installs the pack again rather
/// than relaunch the changed app.
#[test]
fn a_file_changed_inside_the_installed_app_is_not_trusted() {
    let rig = Rig::new("h8-tampered");
    rig.build("a");
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    fs::write(Path::new(container.trim()).join("Shopper"), b"tampered").unwrap();
    let hit = rig.build("a");
    assert!(hit.build.is_none(), "{:?}", hit.pack);
    assert_eq!(
        super::shared::on_device(&rig.sim.dir),
        thin(ARM64_LE),
        "the hit relaunched a changed app (installed: {:?})",
        served(&hit).installed
    );
}

/// The bundle a build puts on the device is stamped before the install (`device::stamp`), the kept tree's product
/// never: what xcodebuild wrote keeps the time it wrote, and the device's copy has a stamp's.
#[test]
fn a_build_stamps_the_copy_it_installs_and_never_the_kept_trees_product() {
    let rig = Rig::new("bp-stamped-copy");
    let year_2020 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800);
    let modified = |p: PathBuf| fs::metadata(p).unwrap().modified().unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    let env = rig.cache("a").env("app", None);
    let kept = env
        .derived_data
        .join("Build/Products/Debug-iphonesimulator/Shopper.app/Shopper");
    assert!(modified(kept) > year_2020);
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    assert!(modified(PathBuf::from(container.trim()).join("Shopper")) < year_2020);
}

/// A build holds its kept tree through its install and launch, `--build always` as any build, and has let it go when
/// it returns; so another build of the tree waits for an install and a launch more, on top of this build's whole
/// xcodebuild. Seen by a `simctl` that notes each launch made while the tree's lock file is there. That the hold
/// lasts through the record is `after_launch.rs`'s.
#[test]
fn a_build_holds_its_tree_through_its_launch_and_has_let_it_go_when_it_returns() {
    let rig = Rig::new("bp-tree-let-go");
    let env = rig.cache("a").env("app", None);
    let lock = crate::build::tree::lock_path(&env.derived_data);
    let simctl = rig.sim.dir.join("simctl");
    fs::rename(&simctl, rig.sim.dir.join("simctl.real")).unwrap();
    let noting = format!(
        "#!/bin/sh\nD=$(dirname \"$0\")\n[ -e '{}' ] && echo \"$*\" >> \"$D/tree-held\"\nexec \"$D/simctl.real\" \"$@\"\n",
        lock.display()
    );
    crate::tests::script(&simctl, &noting);
    let launches_held = || {
        let held = fs::read_to_string(rig.sim.dir.join("tree-held")).unwrap_or_default();
        held.lines().filter(|l| l.contains("launch")).count()
    };
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    assert!(rig.sim.calls().contains(&"launch".to_string()));
    assert_eq!(launches_held(), 1, "the tree was let go before the launch");
    assert!(!lock.exists(), "the tree is still held");
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    rig.run("a", &rig.request("Debug", &[]), &always);
    assert_eq!(launches_held(), 2, "--build always let the tree go");
    assert!(!lock.exists(), "the tree is still held");
}
