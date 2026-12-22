//! A build whose app is made somewhere else than the products folder the pack reads, and an up-to-date build that
//! makes nothing: the kept tree's `.app` is this build's only when the build's own description makes it there.

use super::*;

/// What a build of a native edit would make: bytes no earlier build left.
fn edited_binary() -> Vec<u8> {
    let mut binary = thin(ARM64_LE);
    binary.extend(b"-the-new-native-code");
    binary
}

/// Whether the device holds the app of the first build's bytes.
fn device_holds_the_first_app(rig: &Rig) -> bool {
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    fs::read(Path::new(container.trim()).join("Shopper")).unwrap() == thin(ARM64_LE)
}

/// A setting of the agent's that builds the app outside the kept tree's products folder (each the real tool
/// moved, `-showBuildSettings` of Xcode 27.2), on the command line or in its xcconfig: no lookup and no record,
/// `off (product_moved)`, however often it is asked, so the older build's app left in the folder is never packed
/// under the edited inputs' key nor served.
#[test]
fn a_setting_that_moves_the_app_is_off_and_never_packs_the_older_app() {
    let rig = Rig::new("bp-moved");
    rig.build("a");
    rig.repo.write("ios/Podfile", "pod 'New'");
    fs::write(rig.bin.join("product-binary"), edited_binary()).unwrap();
    let elsewhere = rig.bin.join("elsewhere").display().to_string();
    let xcconfig = rig.bin.join("agent.xcconfig");
    fs::write(&xcconfig, format!("SYMROOT = {elsewhere}\n")).unwrap();
    let movers = [
        format!("SYMROOT={elsewhere}"),
        format!("BUILD_DIR={elsewhere}"),
        format!("CONFIGURATION_BUILD_DIR={elsewhere}"),
        format!("TARGET_BUILD_DIR={elsewhere}"),
        "CONFIGURATION=Release".into(),
        "EFFECTIVE_PLATFORM_NAME=-other".into(),
        "DEPLOYMENT_LOCATION=YES".into(),
        "SUPPORTED_PLATFORMS=iphoneos".into(),
        "WRAPPER_EXTENSION=bundle".into(),
        format!("SYMROOT[sdk=iphonesimulator*]={elsewhere}"),
    ];
    let mut requests: Vec<Vec<String>> = movers.iter().map(|m| vec![m.clone()]).collect();
    requests.push(vec!["-xcconfig".into(), xcconfig.display().to_string()]);
    for args in requests {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let req = rig.request("Debug", &args);
        for _ in 0..3 {
            let outcome = rig.run("a", &req, &rig.wanted());
            let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
                panic!("{args:?}: looked up, packed or started: {:?}", outcome.pack);
            };
            assert_eq!(reason, "product_moved", "{args:?}");
            assert!(detail.contains(" sets "), "{args:?}: {detail}");
        }
    }
    assert_eq!(rig.keys(), 1, "only the first build's pack");
    assert!(device_holds_the_first_app(&rig));
}

/// xcodebuild refuses a second `-configuration` (`option '-configuration' may only be provided once`, Xcode 27.2):
/// the build fails and nothing is packed or started.
#[test]
fn a_second_configuration_option_fails_the_build_and_packs_nothing() {
    let rig = Rig::new("bp-two-configurations");
    let twice = rig.request("Debug", &["-configuration", "Release"]);
    let outcome = rig.run("a", &twice, &rig.wanted());
    assert!(!outcome.ok());
    assert_eq!(built(&outcome).1, &Packed::Failed);
    assert_eq!(rig.keys(), 0);
}

/// A project's own setting moves the app (a native edit to the project, which no argument names): the build makes
/// its app elsewhere and leaves the older build's `.app` untouched in the folder. Its description names the app
/// elsewhere, so that `.app` is never packed under the edited inputs' key, asked once or three times.
#[test]
fn a_project_setting_that_moves_the_app_never_packs_the_older_app() {
    let rig = Rig::new("bp-project-moved");
    rig.build("a");
    let elsewhere = rig.bin.join("elsewhere");
    rig.repo
        .write("ios/products-dir", &elsewhere.display().to_string());
    fs::write(rig.bin.join("product-binary"), edited_binary()).unwrap();
    for _ in 0..3 {
        let outcome = rig.run("a", &rig.request("Debug", &[]), &rig.wanted());
        let (Why::Missed(_), Packed::Not(why), None) = built(&outcome) else {
            panic!("packed or started the older app: {:?}", outcome.pack);
        };
        assert!(
            why.ends_with(
                "Shopper.app is no product of this build: its build description makes no app there"
            ),
            "{why}"
        );
    }
    assert!(
        elsewhere.join("Shopper.app").is_dir(),
        "the build made its app"
    );
    assert_eq!(rig.keys(), 1);
    assert!(device_holds_the_first_app(&rig));
}

/// An up-to-date build rewrites nothing and appends no line, and the description it used still makes the app in the
/// folder: that `.app` is its product, packed (here by `--build always`, which replaces the held pack). Without a
/// description to read, only an app the build changed is its own.
#[test]
fn an_up_to_date_build_is_packed_by_its_description_and_without_one_only_a_changed_app() {
    let rig = Rig::new("bp-up-to-date");
    rig.build("a");
    rig.flag("xcb-null");
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let req = rig.request("Debug", &[]);
    assert_eq!(built(&rig.run("a", &req, &always)).1, &Packed::Stored);
    rig.flag("xcb-no-description");
    let unread = rig.run("a", &req, &always);
    let (_, Packed::Not(why), None) = built(&unread) else {
        panic!("packed an app the build did not change, with no description");
    };
    assert!(
        why.contains("was not made by this build, and its build description could not be read"),
        "{why}"
    );
    fs::remove_file(rig.bin.join("xcb-null")).unwrap();
    assert_eq!(built(&rig.run("a", &req, &always)).1, &Packed::Stored);
}

/// The real tool's null build appends nothing to `prior-build-descriptions.txt` and leaves its times alone: the
/// description it used is the last line an earlier build of the same request wrote, and its product is packed. Asked
/// with `--build always`, the first review's case of the second.
#[test]
fn a_real_null_build_is_packed() {
    let rig = Rig::new("bp-null-always");
    rig.build("a");
    rig.flag("xcb-null");
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    let run = rig.run("a", &rig.request("Debug", &[]), &always);
    assert_eq!(
        built(&run).1,
        &Packed::Stored,
        "{}",
        pack_line(&run.pack, 0)
    );
}

/// A pack that is gone (evicted, deleted, or never stored for another reason) while the kept tree is up to date: the
/// next build is a null build, packed by the description it used, and every run after it is a hit. Before, only a
/// native edit ever produced a pack again.
#[test]
fn after_a_pack_is_forgotten_an_up_to_date_tree_packs_again() {
    let rig = Rig::new("bp-null-forgotten");
    rig.build("a");
    rig.flag("xcb-null");
    for key in fs::read_dir(rig.root.join("apps/v1/keys")).unwrap() {
        fs::remove_file(key.unwrap().path()).unwrap();
    }
    let again = rig.build("a");
    assert_eq!(
        built(&again).1,
        &Packed::Stored,
        "{}",
        pack_line(&again.pack, 0)
    );
    for _ in 0..3 {
        served(&rig.build("a"));
    }
    assert_eq!(rig.xcodebuilds(), 2);
}

/// A fresh checkout's first build makes `project.xcworkspace` in the project, a folder above a keyed input that
/// gained children during the build. The folder keeps its identity, so the first build is packed, and the second run
/// is a hit.
#[test]
fn a_fresh_checkout_is_packed_by_its_first_build() {
    let rig = Rig::new("bp-fresh");
    rig.fresh_checkout();
    let first = rig.build("a");
    assert_eq!(
        built(&first).1,
        &Packed::Stored,
        "{}",
        pack_line(&first.pack, 0)
    );
    assert!(rig.repo.dir.join(rig::WORKSPACE).is_dir());
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 1);
}
