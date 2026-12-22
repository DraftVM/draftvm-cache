//! What Xcode does that the pack must read right, each as the real tool did it: actions that build elsewhere, a build
//! location set as user defaults, `XCODE_XCCONFIG_FILE`, an interrupted build, what a product holds besides its app.

use super::*;

/// A native edit and a product of other bytes, so a pack of the older app under the next key would be a stale hit.
fn edit(rig: &Rig) {
    rig.repo.write("ios/Podfile", "pod 'Edited'");
    let other = [thin(ARM64_LE), b"-edited".to_vec()].concat();
    fs::write(rig.bin.join("product-binary"), other).unwrap();
}

/// Whether the device holds the app of the first build's bytes.
fn device_holds_the_first_app(rig: &Rig) -> bool {
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    fs::read(Path::new(container.trim()).join("Shopper")).unwrap() == thin(ARM64_LE)
}

/// `install` puts the app in `DSTROOT` and keeps its build data under `ArchiveIntermediates`, leaving the kept tree's
/// `.app` and description as an earlier build left them; `installhdrs` and `build-for-testing` are no app build
/// either. Each is `off (not_a_build)`: nothing looked up, recorded or installed, and the older app never packed.
#[test]
fn install_and_the_other_actions_that_are_no_app_build_are_off() {
    let rig = Rig::new("bp-install");
    rig.build("a");
    edit(&rig);
    let dst = rig.bin.join("dst");
    let installed = format!("DSTROOT={}", dst.display());
    for args in [
        vec!["install", installed.as_str()],
        vec!["installhdrs"],
        vec!["build-for-testing"],
    ] {
        let outcome = rig.run("a", &rig.request("Debug", &args), &rig.wanted());
        let (Why::Off { reason, detail }, Packed::Unkeyed, None) = built(&outcome) else {
            panic!("{args:?}: {}", pack_line(&outcome.pack, 0));
        };
        assert_eq!(reason, "not_a_build", "{args:?}");
        let action = args[0];
        assert_eq!(
            detail,
            &format!("the arguments ask for {action}, and a pack answers a build only")
        );
    }
    assert!(
        dst.join("Applications/Shopper.app/Shopper").is_file(),
        "install made its app"
    );
    assert_eq!(rig.keys(), 1);
    assert!(device_holds_the_first_app(&rig));
}

/// A custom build location given as user defaults wins over the build's `-derivedDataPath` (the real tool put the
/// products and the build's own data where `-IDECustomBuildProductsPath` and `-IDECustomBuildIntermediatesPath` said):
/// no build ran in the kept tree, so the description an earlier build left there is not this build's, and the older
/// app is never packed, asked once or twice.
#[test]
fn a_build_location_set_as_user_defaults_never_packs_the_older_app() {
    let rig = Rig::new("bp-location");
    rig.build("a");
    edit(&rig);
    let (products, data) = (rig.bin.join("cprod"), rig.bin.join("cint"));
    let args = [
        "-IDEBuildLocationStyle=Custom".to_string(),
        "-IDECustomBuildLocationType=Absolute".into(),
        format!("-IDECustomBuildProductsPath={}", products.display()),
        format!("-IDECustomBuildIntermediatesPath={}", data.display()),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    for _ in 0..2 {
        let outcome = rig.run("a", &rig.request("Debug", &args), &rig.wanted());
        let (Why::Missed(_), Packed::Not(why), None) = built(&outcome) else {
            panic!(
                "packed or started the older app: {}",
                pack_line(&outcome.pack, 0)
            );
        };
        assert!(
            why.ends_with(
                "(no build ran in this kept tree (build.db was not written by this build))"
            ),
            "{why}"
        );
    }
    assert!(
        products.join("Debug-iphonesimulator/Shopper.app").is_dir(),
        "the build made its app"
    );
    assert_eq!(rig.keys(), 1);
    assert!(device_holds_the_first_app(&rig));
}

/// `XCODE_XCCONFIG_FILE` in the environment is read as the agent's xcconfig and never reaches xcodebuild: one that
/// moves the app is `off (product_moved)`; one that does not is keyed and packed; xcodebuild runs without it either way.
#[test]
fn xcode_xcconfig_file_is_read_as_the_agents_and_xcodebuild_runs_without_it() {
    let rig = Rig::new("bp-env-xcconfig");
    let elsewhere = rig.bin.join("elsewhere");
    for (text, moved) in [
        (format!("SYMROOT = {}\n", elsewhere.display()), true),
        ("FOO = 1\n".to_string(), false),
    ] {
        let file = rig.bin.join("env.xcconfig");
        fs::write(&file, text).unwrap();
        let req = BuildRequest {
            env_xcconfig: Some(file.display().to_string()),
            ..rig.request("Debug", &[])
        };
        let inherited = |env: &mut Env| {
            env.vars
                .push(("XCODE_XCCONFIG_FILE".into(), file.display().to_string()));
        };
        let outcome = rig.run_with("a", &req, &rig.wanted(), inherited);
        let state = fs::read_to_string(rig.bin.join("xcb-env-xcconfig")).unwrap();
        assert_eq!(state, "unset\n", "xcodebuild saw XCODE_XCCONFIG_FILE");
        match built(&outcome) {
            (Why::Off { reason, .. }, Packed::Unkeyed, None) if moved => {
                assert_eq!(reason, "product_moved")
            }
            (Why::Missed(_), Packed::Stored, Some(Ok(_))) if !moved => {}
            _ => panic!("{}", pack_line(&outcome.pack, 0)),
        }
    }
    assert!(!elsewhere.exists());
}

/// A build stopped as SIGINT stops xcodebuild (75, `** BUILD INTERRUPTED **`, its description recorded at its start)
/// stores and starts nothing; the next build stores.
#[test]
fn an_interrupted_build_stores_nothing_and_the_next_one_stores() {
    let rig = Rig::new("bp-interrupted");
    rig.flag("xcb-interrupted");
    let stopped = rig.build("a");
    assert!(!stopped.ok());
    assert_eq!(
        built(&stopped),
        (&Why::Missed(Miss::NoPack), &Packed::Failed, &None)
    );
    assert_eq!(rig.keys(), 0);
    fs::remove_file(rig.bin.join("xcb-interrupted")).unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    served(&rig.build("a"));
}

/// An app extension beside the app (`Widget.appex`, a product of its own) is no second app; what the app embeds (its
/// extension, a nested `.app`) goes with it, and a hit's install carries it.
#[test]
fn an_extension_and_a_nested_app_go_with_the_product() {
    let rig = Rig::new("bp-appex");
    rig.flag("xcb-appex");
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    rig.erase_device();
    let hit = rig.build("a");
    assert!(served(&hit).installed.is_some());
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    let container = Path::new(container.trim());
    assert_eq!(
        fs::read_to_string(container.join("PlugIns/Widget.appex/Widget")).unwrap(),
        "widget\n"
    );
    assert_eq!(
        fs::read_to_string(container.join("Watch/Face.app/Face")).unwrap(),
        "face\n"
    );
}

/// What a project's own script phase puts in the app is the product, packed and served as the build left it. The key
/// holds the project and its scripts, so the same inputs make the same app again: a script that copies an older
/// binary in is no wrong hit.
#[test]
fn what_a_script_phase_puts_in_the_app_is_packed_as_the_build_left_it() {
    let rig = Rig::new("bp-script");
    let scripted = [thin(ARM64_LE), b"-from-a-script-phase".to_vec()].concat();
    fs::write(rig.bin.join("xcb-script"), &scripted).unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    rig.erase_device();
    served(&rig.build("a"));
    let container = fs::read_to_string(rig.sim.dir.join("container")).unwrap();
    assert_eq!(
        fs::read(Path::new(container.trim()).join("Shopper")).unwrap(),
        scripted
    );
}

/// A cached build whose compiler crashes (`off (compiler_crashed)`) runs once more without the cache in the same kept
/// tree, once what the crashed run left working there has ended, as the first run waits; that rerun's product is the
/// build's, recorded as any build's, and the next run is a hit.
#[test]
fn a_build_rerun_after_a_compiler_crash_is_packed_as_any_build() {
    let rig = Rig::new("bp-compiler-crash");
    rig.flag("xcb-crash-cached");
    rig.flag("xcb-leaves");
    rig.flag("xcb-left-hold");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let service = rt.block_on(crate::tests::start(&rig.root));
    let cache = BuildCache {
        socket: service.socket.clone(),
        ..rig.cache("a")
    };
    let env = cache.env("app", Some(&service.socket));
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[]);
    let store = cache.plugin_store();
    fs::write(
        rig.bin.join("xcb-store"),
        store.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let req = rig.request("Debug", &[]);
    let run = || {
        rt.block_on(run_packed(
            &tools,
            &req,
            "app",
            &env,
            &cache,
            &rig.wanted(),
            false,
        ))
        .unwrap()
    };
    let left_flag = rig.bin.join("xcb-left");
    let hold_flag = rig.bin.join("xcb-left-hold");
    let raced_flag = rig.bin.join("xcb-raced");
    struct Release(std::path::PathBuf);
    impl Drop for Release {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let first = std::thread::scope(|s| {
        let building = s.spawn(run);
        let release = Release(hold_flag);
        // Wait until the crashed run's leftover process has exec'd, check it holds the rebuild (rule 16), then release.
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !left_flag.exists() {
            assert!(
                !building.is_finished(),
                "build ended before leftover started"
            );
            assert!(std::time::Instant::now() < until, "leftover never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(
            !building.is_finished() && !raced_flag.exists(),
            "the rerun started before the crashed run's process ended"
        );
        drop(release);
        building.join().unwrap()
    });
    let build = first.build.as_ref().expect("a build");
    assert!(build.ok);
    let crashed = crate::buildcache::Status::Off {
        reason: crate::buildcache::Reason::CompilerCrashed,
    };
    assert_eq!(build.cache.status, crashed);
    assert_eq!(
        built(&first).1,
        &Packed::Stored,
        "{}",
        pack_line(&first.pack, 0)
    );
    assert_eq!(rig.xcodebuilds(), 2, "the cached build and its one rerun");
    assert!(
        rig.bin.join("xcb-left").exists(),
        "the crashed run left nothing"
    );
    assert!(
        !rig.bin.join("xcb-raced").exists(),
        "the rerun started while the crashed run's process worked in the tree"
    );
    assert!(
        !store.join("left").exists(),
        "the stores were deleted before the crashed run's process ended"
    );
    served(&run());
    assert_eq!(rig.xcodebuilds(), 2);
    rt.block_on(service.stop());
}
