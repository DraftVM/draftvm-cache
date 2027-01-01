//! When there is no lookup, what of a request moves the key, and a build whose product is not packed.

use super::*;
use crate::apppack::{Destination, Target};

/// Every way to no lookup is `off` with its reason and a build, never an error: a device the set lacks or that is
/// not booted, a `simctl` that cannot list, an action that is no build, a device destination.
#[test]
fn each_way_to_no_lookup_is_off_with_its_reason_and_a_build() {
    let rig = Rig::new("bp-off");
    let off = |outcome: &Outcome| match built(outcome) {
        (Why::Off { reason, detail }, Packed::Unkeyed, None) => (reason.clone(), detail.clone()),
        other => panic!("not off: {other:?}"),
    };
    let plain = rig.request("Debug", &[]);
    let on = |udid: &str| Wanted {
        device: Some(udid.parse().unwrap()),
        ..rig.wanted()
    };
    let stranger = rig.run("a", &plain, &on("00000000-0000-0000-0000-000000000000"));
    assert_eq!(
        off(&stranger),
        (
            "no_device".into(),
            "the device set has no device 00000000-0000-0000-0000-000000000000".into()
        )
    );
    let shut = rig.run("a", &plain, &on("66AB0754-587C-4FEF-9A9B-0EA6F651748D"));
    assert_eq!(
        off(&shut),
        (
            "no_device".into(),
            "device 66AB0754-587C-4FEF-9A9B-0EA6F651748D is not booted".into()
        )
    );
    let tested = rig.run(
        "a",
        &rig.request("Debug", &["clean", "test"]),
        &rig.wanted(),
    );
    assert_eq!(
        off(&tested),
        (
            "not_a_build".into(),
            "the arguments ask for test, and a pack answers a build only".into()
        )
    );
    let mut to_device = rig.request("Debug", &[]);
    to_device.destination = "generic/platform=iOS".into();
    assert_eq!(off(&rig.run("a", &to_device, &rig.wanted())).0, "device");
    assert_eq!(rig.xcodebuilds(), 4);
    assert_eq!(rig.keys(), 0);
    // A runtime that is no iOS, then a listing that fails: the same reason, each with its own words.
    let listing = fs::read_to_string(rig.sim.dir.join("listing")).unwrap();
    fs::write(
        rig.sim.dir.join("listing"),
        listing.replace("iOS-27-0", "tvOS-27-0"),
    )
    .unwrap();
    assert_eq!(
        off(&rig.build("a")).1,
        format!("device {UDID} runs com.apple.CoreSimulator.SimRuntime.tvOS-27-0, not iOS")
    );
    fs::write(rig.sim.dir.join("listing"), "not json").unwrap();
    let unlisted = off(&rig.build("a"));
    assert_eq!(unlisted.0, "no_device");
    assert!(
        unlisted
            .1
            .starts_with("the devices could not be listed: simctl list devices -j: "),
        "{}",
        unlisted.1
    );
    assert_eq!(rig.xcodebuilds(), 6);
}

/// A build the runner refuses is refused with the pack off for the same reason; `clean` and `build` are a build.
#[test]
fn a_refused_build_is_off_for_the_runners_reason_and_clean_build_is_looked_up() {
    let rig = Rig::new("bp-refused");
    let refused = rig.run("a", &rig.request("Debug", &["-sdk"]), &rig.wanted());
    assert!(!refused.ok());
    let (Why::Off { reason, detail }, Packed::Failed, None) = built(&refused) else {
        panic!("not refused: {:?}", refused.pack);
    };
    assert_eq!(reason, "args_refused");
    assert!(
        detail.starts_with("-sdk ends your arguments, actions aside"),
        "{detail}"
    );
    assert_eq!(rig.xcodebuilds(), 0);
    assert!(
        rig.sim.calls().is_empty(),
        "refused before the device was asked"
    );
    assert_eq!(rig.log("a").lines().count(), 1, "{}", rig.log("a"));
    let cleaned = rig.request("Debug", &["clean", "build"]);
    assert_eq!(
        built(&rig.run("a", &cleaned, &rig.wanted())).1,
        &Packed::Stored
    );
    served(&rig.run("a", &cleaned, &rig.wanted()));
    assert_eq!(rig.xcodebuilds(), 1);
}

/// What changes the product without changing a native input moves the key: an argument of the agent's, a variable
/// of the environment. What a shell changes by itself does not.
#[test]
fn an_argument_or_a_variable_that_changes_the_product_is_another_key() {
    let rig = Rig::new("bp-request");
    rig.build("a");
    let flagged = rig.request("Debug", &["SWIFT_ACTIVE_COMPILATION_CONDITIONS=STAGING"]);
    assert_eq!(
        built(&rig.run("a", &flagged, &rig.wanted())).1,
        &Packed::Stored
    );
    served(&rig.run("a", &flagged, &rig.wanted()));
    let with = |name: &str, value: &str| {
        let mut wanted = rig.wanted();
        wanted.environment.push((name.into(), value.into()));
        wanted
    };
    let new_arch = with("RCT_NEW_ARCH_ENABLED", "1");
    assert_eq!(
        built(&rig.run("a", &rig.request("Debug", &[]), &new_arch)).1,
        &Packed::Stored
    );
    assert_eq!((rig.xcodebuilds(), rig.keys()), (3, 3));
    served(&rig.run("a", &rig.request("Debug", &[]), &with("PWD", "/elsewhere")));
    assert_eq!(rig.xcodebuilds(), 3);
}

/// A build that passed and whose product is not one to pack: no `.app`, two of them, one that cannot be judged or
/// is not for the device. Nothing is stored or installed, and the result says why.
#[test]
fn a_product_that_cannot_be_packed_is_not_stored_or_installed_and_says_why() {
    let rig = Rig::new("bp-unpacked");
    let products = rig
        .cache("a")
        .env("app", None)
        .derived_data
        .join("Build/Products/Debug-iphonesimulator");
    let not = |outcome: &Outcome| match built(outcome) {
        (Why::Missed(Miss::NoPack), Packed::Not(why), None) => why.clone(),
        other => panic!("packed or installed: {other:?}"),
    };
    rig.flag("xcb-no-app");
    // A file named like a bundle is none.
    fs::create_dir_all(&products).unwrap();
    fs::write(products.join("Stray.app"), "").unwrap();
    assert_eq!(
        not(&rig.build("a")),
        "the build left no app in Xcode's folder for Debug Simulator apps"
    );
    fs::remove_file(rig.bin.join("xcb-no-app")).unwrap();
    rig.flag("xcb-two-apps");
    assert_eq!(
        not(&rig.build("a")),
        "this scheme builds 2 apps, Other.app and Shopper.app; pass a scheme that builds one"
    );
    fs::remove_file(rig.bin.join("xcb-two-apps")).unwrap();
    fs::remove_dir_all(products.join("Other.app")).unwrap();
    fs::write(
        rig.bin.join("product-info"),
        INFO.replace("DTXcodeBuild=27B52\n", ""),
    )
    .unwrap();
    let unjudged = not(&rig.build("a"));
    assert!(
        unjudged.starts_with("the product cannot be judged: "),
        "{unjudged}"
    );
    assert!(
        unjudged.contains("has no string DTXcodeBuild"),
        "{unjudged}"
    );
    fs::write(
        rig.bin.join("product-info"),
        INFO.replace("iphonesimulator", "iphoneos"),
    )
    .unwrap();
    assert_eq!(
        not(&rig.build("a")),
        "the product is not for this device (device_build)"
    );
    assert_eq!(
        (rig.xcodebuilds(), rig.keys(), rig.installs()),
        (4, 0, "0".into())
    );
    // No products folder at all.
    fs::remove_dir_all(products.parent().unwrap()).unwrap();
    rig.flag("xcb-no-app");
    let request = rig.request("Other", &[]);
    fs::remove_dir_all(products.parent().unwrap().parent().unwrap()).ok();
    let none = rig.run("a", &request, &rig.wanted());
    assert!(
        matches!(built(&none).1, Packed::Not(why) if why.contains("the build left no app in Xcode's folder for Other"))
    );
}

/// A product the store will not keep (recipe RN packs only Debug) is still put on the device, and the reason is in the
/// result and in the build's log. Its id is its bytes' whatever the store keeps (its files land before the install):
/// a device that holds those bytes is only relaunched, and other bytes are installed.
#[test]
fn a_build_the_store_skips_is_still_put_on_the_device_and_the_log_says_why() {
    let rig = Rig::new("bp-skipped");
    let release = rig.request("Release", &[]);
    for (n, installs) in [(1, "1"), (2, "1"), (3, "2")] {
        if n == 3 {
            let other = [thin(ARM64_LE), b"-other-bytes".to_vec()].concat();
            fs::write(rig.bin.join("xcb-script"), other).unwrap();
        }
        let outcome = rig.run("a", &release, &rig.wanted());
        let (_, Packed::Not(why), _) = built(&outcome) else {
            panic!("stored: {:?}", outcome.pack);
        };
        assert!(
            why.starts_with("configuration Release: only a Debug product"),
            "{why}"
        );
        assert_eq!(installed(&outcome), n != 2, "build {n}");
        assert_eq!((rig.xcodebuilds(), rig.installs()), (n, installs.into()));
        let PackReport::Built { key, .. } = &outcome.pack else {
            panic!("a build");
        };
        let line = format!("draftvm: the app pack {key} was not stored: {why}\n");
        assert!(rig.log("a").ends_with(&line), "{}", rig.log("a"));
    }
    assert_eq!(rig.keys(), 0);
}

/// `--json`: the runner's flat keys with `pack` beside them after a build; after a hit no key of the cache's at all.
#[test]
fn the_json_line_carries_the_pack_and_after_a_hit_nothing_of_the_cache() {
    let rig = Rig::new("bp-json");
    let first = rig.build("a").to_json();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        keys(&first),
        [
            "hits",
            "log",
            "misses",
            "ok",
            "overridden",
            "pack",
            "seconds",
            "status"
        ]
    );
    assert_eq!(first["pack"]["status"], "miss");
    assert_eq!(first["pack"]["reason"], "no_pack");
    assert_eq!(first["pack"]["installed"], true);
    // `pack`'s keys sorted, as the line's own are.
    assert_eq!(
        keys(&first["pack"]),
        [
            "installMs",
            "installed",
            "key",
            "launchMs",
            "reason",
            "status"
        ]
    );
    let hit = rig.build("a");
    let json = hit.to_json();
    assert_eq!(keys(&json), ["ok", "pack", "seconds"]);
    assert_eq!(json["ok"], true);
    assert_eq!(json["seconds"], hit.seconds);
    assert!(hit.seconds > 0.0);
    assert_eq!(json["pack"]["status"], "hit");
    assert_eq!(json["pack"]["key"], first["pack"]["key"]);
    assert!(json["pack"].get("reason").is_none());
    // The device held the product: relaunched, so no install ran.
    assert_eq!(
        (&json["pack"]["installed"], json["pack"].get("installMs")),
        (&Value::Bool(false), None)
    );
}

/// A kept tree holds what every earlier build left: a build that makes no app (a scheme with none) leaves the earlier
/// build's `.app` in the folder, and its description makes no app there, so it is never packed as this build's. A
/// build that makes nothing because it is up to date, asked anything, is packed by its description.
#[test]
fn an_app_another_build_left_in_the_kept_tree_is_never_packed_as_this_builds() {
    let rig = Rig::new("bp-stale");
    rig.build("a");
    rig.flag("xcb-no-app");
    let kit = BuildRequest {
        scheme: "Kit".into(),
        ..rig.request("Debug", &[])
    };
    let outcome = rig.run("a", &kit, &rig.wanted());
    let (Why::Missed(Miss::NoPack), Packed::Not(why), None) = built(&outcome) else {
        panic!("packed another build's app: {:?}", outcome.pack);
    };
    assert!(
        why.ends_with(
            "Shopper.app in Xcode's folder for Debug Simulator apps was not made by this build"
        ),
        "{why}"
    );
    assert_eq!((rig.keys(), rig.installs()), (1, "1".into()));
    fs::remove_file(rig.bin.join("xcb-no-app")).unwrap();
    // A build that makes nothing, up to date in its own kept tree: the tree's product is its own.
    let no_device = Wanted {
        device: None,
        ..rig.wanted()
    };
    let quiet = rig.request("Debug", &["-quiet"]);
    rig.run("b", &quiet, &no_device);
    rig.flag("xcb-null");
    let null = rig.run("b", &quiet, &rig.wanted());
    assert_eq!(built(&null).1, &Packed::Stored);
    // The same bytes as lane a's product, which the device holds: started, nothing installed.
    assert!(matches!(built(&null).2, Some(Ok(started)) if started.installed.is_none()));
    // Asked something else that changes no product, and still up to date: its description makes the app there.
    let verbose = rig.run("b", &rig.request("Debug", &["-verbose"]), &rig.wanted());
    assert_eq!(built(&verbose).1, &Packed::Stored);
}

/// What the key is made of beyond the native inputs: the build's own architecture, the device the listing names,
/// the namespace of the app, and the request's digest as the toolchain.
#[test]
fn the_lookup_is_of_the_builds_architecture_the_listed_device_and_the_requests_digest() {
    let rig = Rig::new("bp-lane");
    let (cache, req, mut wanted) = (rig.cache("a"), rig.request("Debug", &[]), rig.wanted());
    wanted.environment.extend([
        ("XCODE_XCCONFIG_FILE".into(), "/w/agent.xcconfig".into()),
        ("DRAFTVM_CACHE_DIR".into(), "/shell/cache".into()),
    ]);
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let (agent, _) = crate::build::admit(&req, &cache).unwrap();
    let env = cache.env("app", None);
    let admitted = (agent, "digest".to_string());
    let lane = Lane::ready(&tools, &req, "app", &cache, &env, &wanted, &admitted).unwrap();
    assert_eq!(
        lane.target,
        Target {
            scheme: "App".into(),
            configuration: "Debug".into(),
            archs: "arm64".into(),
            destination: Destination::Simulator {
                device_type: "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro".into(),
                runtime: "com.apple.CoreSimulator.SimRuntime.iOS-27-0".into(),
            },
        }
    );
    assert_eq!(
        (lane.ns.app.as_str(), lane.toolchain.as_str(), lane.always),
        ("app", "digest", false)
    );
    assert_eq!(lane.ns, cache.namespace("app"));
    assert_eq!(lane.checkout, rig.repo.dir.join("ios"));
    assert_eq!(lane.devices.dir, rig.root.join("apps/devices"));
    // The environment the key reads is xcodebuild's: the runner's variables over the shell's, its xcconfig unset.
    let var = |name: &str| (lane.request().env)(name);
    let ours = |name: &str| {
        env.vars
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into())
    };
    assert_eq!(var("DRAFTVM_CACHE_DIR"), ours("DRAFTVM_CACHE_DIR"));
    assert!(var("DRAFTVM_CACHE_DIR").is_some());
    assert_eq!(var("XCODE_XCCONFIG_FILE"), None);
    assert_eq!(var("PATH"), Some("/usr/bin".into()));
    assert_eq!(var("UNSET_ANYWHERE"), None);
}

/// Row 7: the whole `apps/` folder deleted while idle: the next build makes it again, stores, and the build after hits.
#[test]
fn the_apps_folder_deleted_while_idle_is_made_again_and_converges() {
    let rig = Rig::new("h7-apps-gone");
    rig.build("a");
    fs::remove_dir_all(rig.root.join("apps")).unwrap();
    let again = rig.build("a");
    assert_eq!(built(&again).1, &Packed::Stored);
    assert!(rig.build("a").build.is_none());
    assert_eq!(super::shared::on_device(&rig.sim.dir), thin(ARM64_LE));
}
