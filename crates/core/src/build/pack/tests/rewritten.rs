//! A header a dependency's script phase writes again on every build, with the same bytes (a maps library on a real
//! app), through the wiring: the step before xcodebuild hashes what the kept tree's last build listed.

use super::*;
use std::path::PathBuf;

const HEADER: &str = "node_modules/maps/ios/Generated.h";

/// The first build is not packed and lists the header; the second, whose step before xcodebuild hashed it, is
/// packed; a JavaScript edit is then a hit; the header changed outside a build is a miss naming it, and that build
/// is packed again.
#[test]
fn a_header_a_script_phase_rewrites_on_every_build_is_packed_from_the_second_build() {
    let rig = Rig::new("bp-rewrites");
    let header = rig.repo.dir.join(HEADER);
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(&header, "#define MAPS_GOOGLE 0\n").unwrap();
    fs::write(rig.bin.join("xcb-rewrites"), header.display().to_string()).unwrap();
    let env = rig.cache("a").env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    let first = rig.build("a");
    let not = Packed::Not(format!("{HEADER} changed after the build started"));
    assert_eq!(built(&first).1, &not);
    let second = rig.build("a");
    assert_eq!(built(&second).1, &Packed::Stored);
    rig.repo.write("src/App.tsx", "app 2");
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 2);
    fs::write(&header, "#define MAPS_GOOGLE 1\n").unwrap();
    let changed = rig.build("a");
    let (why, packed, _) = built(&changed);
    let Why::Missed(Miss::LearnedChanged { changed: names, .. }) = why else {
        panic!("not a learned change: {why:?}");
    };
    assert_eq!(names.names, [HEADER]);
    assert_eq!(packed, &Packed::Stored);
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 3);
}

/// The same header under the compile cache, where a file a cached build read and that changed while it ran gets the
/// build once more (`build/changed.rs`): the kept tree's first cached build runs xcodebuild twice, says why and names
/// the header in `retried`, and is not packed; the second hashed the header before it, runs once and is packed; a
/// JavaScript edit is then a hit. One more run in all, on the tree's first build.
#[test]
fn a_header_a_script_phase_rewrites_on_every_build_costs_one_more_cached_run_on_the_trees_first_build_only(
) {
    let rig = Rig::new("bp-rewrites-cached");
    let header = rig.repo.dir.join(HEADER);
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(&header, "#define MAPS_GOOGLE 0\n").unwrap();
    fs::write(rig.bin.join("xcb-rewrites"), header.display().to_string()).unwrap();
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
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    let (xcodebuild, plutil) = rig.tools();
    let tools = Tools {
        xcodebuild: &xcodebuild,
        plutil: &plutil,
        simctl: rig.sim.devices.simctl.clone(),
    };
    let req = rig.request("Debug", &[]);
    let run = || {
        let wanted = rig.wanted();
        rt.block_on(run_packed(
            &tools, &req, "app", &env, &cache, &wanted, false,
        ))
        .unwrap()
    };
    let first = run();
    let build = first.build.as_ref().expect("a build");
    assert!(build.ok);
    assert_eq!(build.retried.as_ref(), Some(&header));
    assert_eq!(
        rig.xcodebuilds(),
        2,
        "the cached build and its one more run"
    );
    let not = Packed::Not(format!("{HEADER} changed after the build started"));
    assert_eq!(built(&first).1, &not);
    // Listed by its path from the checkout's root the lookup found: the header is outside the container's folder.
    let listed = fs::read_to_string(env.derived_data.join(crate::build::changed::LIST));
    assert_eq!(listed.unwrap(), format!("{HEADER}\n"));
    assert!(
        rig.log("a")
            .contains("Generated.h changed while this cached build ran, and the build passed"),
        "{}",
        rig.log("a")
    );
    let second = run();
    assert_eq!(second.build.as_ref().and_then(|b| b.retried.clone()), None);
    assert_eq!(built(&second).1, &Packed::Stored);
    assert_eq!(rig.xcodebuilds(), 3);
    rig.repo.write("src/App.tsx", "app 2");
    served(&run());
    assert_eq!(rig.xcodebuilds(), 3);
    rt.block_on(service.stop());
}

/// A header put back with an older time between two builds: the runner sets its time before xcodebuild and the second
/// build reads the restored bytes, but the record judges changes from the restore question's start, before that
/// touch, so that build is not packed (a file put back in that gap would be packed as the wrong bytes); the third,
/// with nothing touched, is. The first build's pack, which read the header's old bytes, went before that refusal, and
/// the reason says so.
#[test]
fn a_build_after_a_restore_is_not_packed_and_the_next_is() {
    let rig = Rig::new("bp-restore-pack");
    let header = rig.repo.dir.join("node_modules/kit/Kit.h");
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(&header, "#define K 1\n").unwrap();
    let env = rig.cache("a").env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    let first = rig.build("a");
    assert_eq!(built(&first).1, &Packed::Stored);
    std::thread::sleep(std::time::Duration::from_millis(50));
    let an_hour_ago = std::time::SystemTime::now() - crate::apppack::testrepo::HOUR;
    crate::apppack::testrepo::put_back(&header, "#define K 2\n", an_hour_ago);
    let second = rig.build("a");
    let not = "node_modules/kit/Kit.h changed after the build started; the app pack held under the key was deleted \
               before this, so the next run builds again";
    assert_eq!(built(&second).1, &Packed::Not(not.to_string()));
    assert_eq!(rig.keys(), 0);
    let restored = second.build.as_ref().and_then(|b| b.restored);
    assert_eq!(restored.map(|r| r.files), Some(1));
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
}

/// A header outside the checkout put back with an older time: the runner may not set its time, so the build may have
/// compiled its old bytes, and neither it nor a build after it is packed until the file changes, though each puts its
/// app on the device and says why it was not stored; an edit, which gives it a new time, is packed again.
#[test]
fn a_build_whose_restore_left_a_file_is_not_packed_until_the_file_changes() {
    let (rig, header) = left_rig("bp-restore-left", "#define K 2\n");
    let not = Packed::Not(super::super::keep::LEFT.to_string());
    for _ in 0..2 {
        let left = rig.build("a");
        assert_eq!(built(&left).1, &not);
        let started = matches!(built(&left).2, Some(Ok(_)));
        assert!(
            started,
            "a build that left a file still starts its app on the device"
        );
        let restored = left.build.as_ref().and_then(|b| b.restored);
        assert_eq!(restored.map(|r| (r.files, r.left)), Some((1, 1)));
    }
    fs::write(&header, "#define K 3\n").unwrap();
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
}

/// A rig whose first build, in lane `a`, read a header outside the checkout and was packed; the header then put back
/// holding `back` with an hour's older time, so the next build in that kept tree leaves it.
fn left_rig(name: &str, back: &str) -> (Rig, PathBuf) {
    let rig = Rig::new(name);
    let header = rig.repo.dir.parent().unwrap().join("store/Kit.h");
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(&header, "#define K 1\n").unwrap();
    let env = rig.cache("a").env("app", None);
    fs::create_dir_all(&env.derived_data).unwrap();
    build_db(&env.derived_data, &[format!("N{}", header.display())]);
    assert_eq!(built(&rig.build("a")).1, &Packed::Stored);
    std::thread::sleep(std::time::Duration::from_millis(50));
    let an_hour_ago = std::time::SystemTime::now() - crate::apppack::testrepo::HOUR;
    crate::apppack::testrepo::put_back(&header, back, an_hour_ago);
    (rig, header)
}

/// A build that left a file is never stored where no pack is held under its key either, `--build always` or not: no
/// `judge` decides there, the refusal alone.
#[test]
fn a_left_build_with_no_pack_held_under_its_key_is_never_stored() {
    for always in [false, true] {
        let (rig, _) = left_rig(&format!("bp-left-unheld-{always}"), "#define K 2\n");
        let keys = rig.root.join("apps/v1/keys");
        fs::remove_dir_all(&keys).unwrap();
        fs::create_dir_all(&keys).unwrap();
        assert_eq!(rig.keys(), 0);
        let wanted = Wanted {
            always,
            ..rig.wanted()
        };
        let left = rig.run("a", &rig.request("Debug", &[]), &wanted);
        let not = Packed::Not(super::super::keep::LEFT.to_string());
        assert_eq!(built(&left).1, &not, "always {always}");
        assert_eq!(rig.keys(), 0, "always {always}");
    }
}

/// A held pack that is to give way still goes when the build that would replace it left a file and so is recorded
/// nowhere: `--build always`, the agent's exit from a pack it does not trust, and a pack whose app crashed while this
/// build's runs. No pack is kept, and the next build, in this lane or another, builds again, where the held pack
/// stayed and was served. The header goes back with its first bytes, so the key and the held pack's inputs still
/// match.
#[test]
fn a_held_pack_that_is_to_give_way_goes_though_the_build_left_a_file() {
    for crashed in [false, true] {
        let (rig, _) = left_rig(&format!("bp-left-give-way-{crashed}"), "#define K 1\n");
        fs::write(
            rig.bin.join("product-binary"),
            [thin(ARM64_LE), b"-rebuilt".to_vec()].concat(),
        )
        .unwrap();
        let wanted = Wanted {
            always: !crashed,
            ..rig.wanted()
        };
        if crashed {
            fs::write(rig.sim.dir.join("launch"), "crashes-once\n").unwrap();
        }
        let gave_way = rig.run("a", &rig.request("Debug", &[]), &wanted);
        let line = pack_line(&gave_way.pack, 0);
        assert!(
            matches!(built(&gave_way).1, Packed::Not(_)),
            "{crashed}: {line}"
        );
        assert_eq!(rig.keys(), 0, "{crashed}: {line}");
        let log = rig.log("a");
        assert!(
            log.contains("was deleted: this build's app was to replace the held pack"),
            "{log}"
        );
        assert!(!log.contains("was replaced"), "{log}");
        let next = rig.build(if crashed { "b" } else { "a" });
        assert!(
            next.build.is_some(),
            "{crashed}: {}",
            pack_line(&next.pack, 0)
        );
    }
}
