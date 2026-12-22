//! A crash at launch: one crash on one device deletes no pack another build stored; the build after a hit whose app
//! crashed judges the pack by its product; a product that crashes is never kept, so an app that always crashes is
//! never served.

use super::*;

/// The pack's lines in the build's log.
fn pack_notes(rig: &Rig, lane: &str) -> Vec<String> {
    let log = rig.log(lane);
    log.lines()
        .filter(|l| l.starts_with("draftvm: the app pack "))
        .map(String::from)
        .collect()
}

/// A device's bad moment (the app killed within the watch once, by the device or by anything): lane b's hit crashes,
/// lane b builds, its product is the pack's app byte for byte and runs, so the pack stays and lane a's next run is a
/// hit. The run that saw the crash costs lane b one build and nobody else anything.
#[test]
fn a_device_caused_crash_after_a_hit_keeps_the_healthy_pack() {
    let rig = Rig::new("bp-crash-moment");
    rig.build("a");
    fs::write(rig.sim.dir.join("launch"), "crashes-once\n").unwrap();
    let crashed = rig.build("b");
    let line = pack_line(&crashed.pack, 0);
    let (Why::NotStarted { reason, said }, Packed::Kept(why), Some(Ok(_))) = built(&crashed) else {
        panic!("{line}");
    };
    assert_eq!(*reason, "launch_crashed");
    assert!(
        said.starts_with("the app crashed at launch (pid "),
        "{said}"
    );
    assert_eq!(
        why,
        "its app is this build's, byte for byte, and runs, so the crash was the app's or the device's"
    );
    assert!(
        line.contains("; built below; the held pack is kept: its app is this build's"),
        "{line}"
    );
    let PackReport::Built { key, .. } = &crashed.pack else {
        panic!("a build");
    };
    assert_eq!(
        pack_notes(&rig, "b"),
        [format!(
            "draftvm: the app pack {key}'s app crashed at launch on {UDID}: it stays if the build below makes the same \
             app and that runs"
        )]
    );
    assert_eq!(crashed.to_json()["pack"]["reason"], "launch_crashed");
    assert_eq!(crashed.to_json()["pack"]["status"], "miss");
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 1));
    served(&rig.build("a"));
    assert_eq!(rig.xcodebuilds(), 2);
}

/// Lane b asks `--build always` and its product, the same app, crashes once at launch. `--build
/// always` replaces the held pack only with a product that runs, so lane a's pack stays and lane a builds nothing.
#[test]
fn one_lanes_crash_at_launch_leaves_another_lanes_healthy_pack() {
    let rig = Rig::new("bp-crash-always");
    rig.build("a");
    let always = Wanted {
        always: true,
        ..rig.wanted()
    };
    fs::write(rig.sim.dir.join("launch"), "crashes-once\n").unwrap();
    let b = rig.run("b", &rig.request("Debug", &[]), &always);
    let line = pack_line(&b.pack, 0);
    assert_eq!(
        built(&b).1,
        &Packed::Kept(
            "this build's app crashed at launch, and one crash replaces or deletes no pack".into()
        ),
        "{line}"
    );
    let before = rig.xcodebuilds();
    let a = rig.build("a");
    assert!(
        a.build.is_none(),
        "lane a built again: {}",
        pack_line(&a.pack, 0)
    );
    assert_eq!(rig.xcodebuilds(), before);
}

/// A pack whose app crashes and whose bytes are not what these inputs build now (a corrupt or stale pack): the build
/// after the crash makes another app, which runs and takes the pack's place; the next run serves it, and the device
/// already holds it.
#[test]
fn a_corrupt_pack_that_crashes_is_replaced_by_the_build_that_runs() {
    let rig = Rig::new("bp-crash-replaced");
    rig.build("a");
    fs::write(
        rig.bin.join("product-binary"),
        [thin(ARM64_LE), b"-rebuilt".to_vec()].concat(),
    )
    .unwrap();
    fs::write(rig.sim.dir.join("launch"), "crashes-once\n").unwrap();
    let crashed = rig.build("a");
    let line = pack_line(&crashed.pack, 0);
    let (Why::NotStarted { reason, .. }, Packed::Stored, Some(Ok(_))) = built(&crashed) else {
        panic!("{line}");
    };
    assert_eq!(*reason, "launch_crashed");
    let PackReport::Built { key, .. } = &crashed.pack else {
        panic!("a build");
    };
    assert!(
        pack_notes(&rig, "a").contains(&format!(
            "draftvm: the app pack {key} was replaced: its app crashed at launch, and this build's is another that runs"
        )),
        "{:?}",
        pack_notes(&rig, "a")
    );
    assert_eq!(rig.keys(), 1);
    let hit = rig.build("b");
    assert_eq!(
        served(&hit).installed,
        None,
        "the pack is the product the device holds"
    );
    assert_eq!(rig.xcodebuilds(), 2);
}

/// An app that always crashes at launch is never served after its first crash: the pack another device stored is
/// judged once (its hit crashes, the build's same app crashes too, the pack goes), and from then on every run is a
/// miss and a build whose product is not kept. Each run costs one build (a null one in the kept tree) and one launch
/// with its 0.5 s watch, and never a hit's install, launch and watch on top.
#[test]
fn an_app_that_always_crashes_is_built_every_run_and_never_served() {
    let rig = Rig::new("bp-crash-always-crashes");
    rig.build("a");
    fs::write(rig.sim.dir.join("launch"), "crashes\n").unwrap();
    rig.sim.calls();
    let judged = rig.build("a");
    let line = pack_line(&judged.pack, 0);
    let (Why::NotStarted { .. }, Packed::Not(why), Some(Err(_))) = built(&judged) else {
        panic!("{line}");
    };
    assert_eq!(
        why,
        "the pack's app and this build's both crashed at launch, so the pack is deleted and the next run builds again"
    );
    assert_eq!(rig.keys(), 0);
    let launches = |calls: Vec<String>| calls.iter().filter(|c| c.as_str() == "launch").count();
    assert_eq!(launches(rig.sim.calls()), 2, "the hit's and the build's");
    for n in 3..=5 {
        let run = rig.build("a");
        let line = pack_line(&run.pack, 0);
        let (Why::Missed(Miss::NoPack), Packed::Not(why), Some(Err(_))) = built(&run) else {
            panic!("{line}");
        };
        assert_eq!(
            why,
            "its app crashed at launch, so the next run builds again"
        );
        assert_eq!(launches(rig.sim.calls()), 1, "{line}");
        assert_eq!((rig.xcodebuilds(), rig.keys()), (n, 0));
    }
}

/// A build whose own app crashes at launch keeps nothing for the next run and says so, rather than "packed for the
/// next run" and a next run that serves it, sees it crash and judges it: every run of such an app is a miss and a
/// build (an up-to-date one in the kept tree after the first), with no hit spent on the crashing app.
#[test]
fn a_build_whose_own_app_crashes_at_launch_is_not_packed() {
    let rig = Rig::new("bp-crash-loop");
    fs::write(rig.sim.dir.join("launch"), "crashes\n").unwrap();
    for _ in 0..3 {
        let run = rig.build("a");
        let line = pack_line(&run.pack, 0);
        let (Why::Missed(Miss::NoPack), Packed::Not(why), Some(Err(not))) = built(&run) else {
            panic!("packed, or no build: {line}");
        };
        assert_eq!(
            why, "its app crashed at launch, so the next run builds again",
            "{line}"
        );
        assert!(
            not.why.starts_with("the app crashed at launch (pid "),
            "{line}"
        );
        assert!(!line.contains("packed for the next run"), "{line}");
        assert_eq!(rig.keys(), 0, "{line}");
    }
    assert_eq!(rig.xcodebuilds(), 3);
}
