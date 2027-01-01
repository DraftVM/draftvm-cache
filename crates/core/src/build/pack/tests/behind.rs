//! The fill of a kept tree that is behind the pack a hit served: which hits ask for one, and that a fill that
//! ran is not asked for again. Lane a builds the app at one native state, then another; back at the first, its hit
//! runs no xcodebuild and leaves the tree at the second.

use super::super::built_at;
use super::super::fill::{fill, fills, Filled, Unbuilt};
use super::after_launch::wait_for;
use super::*;
use crate::build::tree;
use std::time::Duration;

const PROJECT: &str = "ios/App.xcodeproj/project.pbxproj";

/// Lane a's environment with a service named, as a cached build has it.
fn lane(rig: &Rig) -> (BuildCache, Env) {
    let cache = rig.cache("a");
    let env = cache.env("app", Some(&cache.socket));
    (cache, env)
}

/// The digest of the native inputs of the pack this hit served.
fn native(hit: &Outcome) -> &str {
    match &hit.pack {
        PackReport::Served { native, .. } => native,
        PackReport::Built { .. } => panic!("no hit"),
    }
}

/// Why a hit of a pack of `native` in lane a would start a fill.
fn asked(rig: &Rig, native: &str) -> Option<Unbuilt> {
    fills(&rig.request("Debug", &[]), &lane(rig).1, native)
}

/// The fill of lane a behind a pack of `native`, uncached as the rig's builds run.
fn filled(rig: &Rig, native: &str) -> Filled {
    filled_after(rig, native, || ())
}

/// As `filled`, `meanwhile` done while the fill waits to start.
fn filled_after(rig: &Rig, native: &str, meanwhile: impl FnOnce() + Send) -> Filled {
    let (cache, _) = lane(rig);
    let env = cache.env("app", None);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(fill(
            &rig.tools().0,
            &rig.request("Debug", &[]),
            (&env, native),
            &cache,
            // On a thread of its own: a build here has a runtime of its own.
            async { std::thread::scope(|s| s.spawn(meanwhile).join().unwrap()) },
        ))
        .unwrap()
}

/// Lane a at its first native state again, served that state's pack, its tree built at another: the first's digest.
fn back(rig: &Rig) -> String {
    rig.build("a");
    rig.repo.write(PROJECT, "p2");
    rig.build("a");
    let second = rig.build("a");
    assert_eq!(asked(rig, native(&second)), None, "built at its own inputs");
    rig.repo.write(PROJECT, "p");
    let hit = rig.build("a");
    assert_ne!(native(&hit), native(&second));
    native(&hit).to_string()
}

#[test]
fn a_hit_into_a_tree_that_is_behind_asks_for_one_fill_and_one_into_a_current_tree_for_none() {
    let rig = Rig::new("bp-behind");
    let first = back(&rig);
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
    let ran = rig.xcodebuilds();
    assert!(matches!(filled(&rig, &first), Filled::Built(b) if b.ok));
    assert_eq!(rig.xcodebuilds(), ran + 1);
    assert_eq!(asked(&rig, &first), None, "filled");
    assert!(matches!(filled(&rig, &first), Filled::Skipped(_)));
    // A JavaScript edit's hit has the same inputs: no fill, however often it comes.
    rig.repo.write("src/App.tsx", "app 2");
    assert_eq!(native(&rig.build("a")), first);
    assert_eq!(asked(&rig, &first), None);
    assert_eq!(rig.xcodebuilds(), ran + 1);
}

/// A build that came and went while the fill waited leaves nothing to fill, though the tree is behind the hit's pack
/// again: the edit straight after the hit costs what it did with no fill, and no fill builds the edit once more.
#[test]
fn a_build_made_while_the_fill_waits_leaves_it_nothing_to_build() {
    let rig = Rig::new("bp-behind-meanwhile");
    let first = back(&rig);
    let ran = rig.xcodebuilds();
    let skipped = filled_after(&rig, &first, || {
        rig.repo.write(PROJECT, "p3");
        assert!(rig.build("a").ok());
    });
    assert!(
        matches!(&skipped, Filled::Skipped(why) if why.contains("before the fill started")),
        "{skipped:?}"
    );
    assert_eq!(rig.xcodebuilds(), ran + 1, "the edit's alone");
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
}

/// A build that began before the fill first looked, its line already written, and failed while the fill waited: its end
/// is written too, so the fill does not build the broken edit and hold the tree against the next one.
#[test]
fn a_build_that_began_before_the_wait_and_failed_in_it_leaves_nothing_to_build() {
    let rig = Rig::new("bp-behind-began");
    let first = back(&rig);
    let (req, derived) = (rig.request("Debug", &[]), lane(&rig).1.derived_data);
    built_at::keep(&derived, &req, None);
    let ran = rig.xcodebuilds();
    let skipped = filled_after(&rig, &first, || {
        built_at::after(&derived, &req, Some("the edit"), false);
    });
    assert!(
        matches!(&skipped, Filled::Skipped(why) if why.contains("before the fill started")),
        "{skipped:?}"
    );
    assert_eq!(rig.xcodebuilds(), ran);
}

/// While a build runs the tree is kept at no inputs, not even those it was built at before, so one killed there leaves a
/// tree every later hit finds behind.
#[test]
fn a_tree_is_behind_every_pack_while_a_build_of_it_runs() {
    let rig = Rig::new("bp-behind-running");
    rig.build("a");
    let before = native(&rig.build("a")).to_string();
    let (req, derived) = (rig.request("Debug", &[]), lane(&rig).1.derived_data);
    assert!(!built_at::behind(&derived, &req, &before));
    let lock = tree::lock_path(&derived);
    let lock = lock.as_os_str().as_encoded_bytes();
    fs::write(rig.bin.join("xcb-lock"), lock).unwrap();
    rig.flag("xcb-hold");
    rig.repo.write(PROJECT, "p2");
    let mid = std::thread::scope(|s| {
        let building = s.spawn(|| rig.build("a"));
        wait_for(&rig.bin.join("xcb-lock-handed"), "the build's xcodebuild");
        let mid = built_at::behind(&derived, &req, &before);
        fs::remove_file(rig.bin.join("xcb-hold")).unwrap();
        assert!(building.join().unwrap().ok());
        mid
    });
    assert!(mid, "the line from the build before it was still there");
}

/// A build still running when the wait ends holds the tree: the fill goes, and the build never waits for it.
#[test]
fn a_build_that_holds_the_tree_when_the_wait_ends_is_not_waited_for() {
    let rig = Rig::new("bp-behind-held");
    let first = back(&rig);
    let ran = rig.xcodebuilds();
    let derived = lane(&rig).1.derived_data;
    let mut held = None;
    let skipped = filled_after(&rig, &first, || {
        held = Some(tree::lock(&derived, Duration::ZERO, false).unwrap());
    });
    assert!(
        matches!(&skipped, Filled::Skipped(why) if why.contains("a build holds")),
        "{skipped:?}"
    );
    assert_eq!(rig.xcodebuilds(), ran);
    drop(held);
}

/// A hit during the wait runs nothing in the tree, so the fill still builds.
#[test]
fn a_hit_made_while_the_fill_waits_does_not_stop_it() {
    let rig = Rig::new("bp-behind-hit");
    let first = back(&rig);
    let ran = rig.xcodebuilds();
    let filled = filled_after(&rig, &first, || {
        assert_eq!(native(&rig.build("a")), first);
    });
    assert!(matches!(filled, Filled::Built(b) if b.ok));
    assert_eq!(rig.xcodebuilds(), ran + 1);
}

/// The fill of an empty tree does not wait: the edit it saves is a whole build.
#[test]
fn a_fill_of_an_empty_tree_starts_at_once() {
    let rig = Rig::new("bp-behind-empty");
    rig.build("a");
    let first = native(&rig.build("a")).to_string();
    let derived = lane(&rig).1.derived_data;
    fs::remove_dir_all(&derived).unwrap();
    fs::create_dir_all(&derived).unwrap();
    let filled = filled_after(&rig, &first, || panic!("waited"));
    assert!(matches!(filled, Filled::Built(b) if b.ok));
}

/// The same sources built with another argument are another pack and the same tree: an agent that switches between two
/// devices, schemes or arguments starts no fill at each switch.
#[test]
fn a_hit_of_another_key_over_the_same_inputs_asks_for_no_fill() {
    let rig = Rig::new("bp-behind-key");
    let other = rig.request("Debug", &["OTHER=1"]);
    rig.build("a");
    let built = rig.run("a", &other, &rig.wanted());
    assert!(
        matches!(built.pack, PackReport::Built { .. }),
        "another key"
    );
    let hit = rig.build("a");
    assert_eq!(asked(&rig, native(&hit)), None);
}

/// A build that failed leaves the tree at no inputs: the hit after it asks.
#[test]
fn a_tree_a_failed_build_left_is_behind_every_pack() {
    let rig = Rig::new("bp-behind-none");
    rig.build("a");
    let first = native(&rig.build("a")).to_string();
    assert_eq!(asked(&rig, &first), None);
    rig.flag("xcb-fails");
    rig.repo.write(PROJECT, "broken");
    assert!(!rig.build("a").ok());
    fs::remove_file(rig.bin.join("xcb-fails")).unwrap();
    // Another lane builds that state and passes: a hit of its pack here finds the tree this failure left.
    rig.build("b");
    let broken = native(&rig.build("b")).to_string();
    assert_ne!(broken, first);
    assert_eq!(asked(&rig, &broken), Some(Unbuilt::Behind));
    rig.repo.write(PROJECT, "p");
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
    assert!(matches!(filled(&rig, &first), Filled::Built(b) if b.ok));
}

/// A build with no key (no device here; a `test` too) leaves the tree at unknown inputs, and no hit fills it: an agent
/// that runs its tests between two hits would start a fill at each.
#[test]
fn a_build_with_no_key_leaves_a_tree_no_hit_fills() {
    let rig = Rig::new("bp-behind-keyless");
    let first = back(&rig);
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
    let no_device = Wanted {
        device: None,
        ..rig.wanted()
    };
    assert!(rig.run("a", &rig.request("Debug", &[]), &no_device).ok());
    assert_eq!(asked(&rig, &first), None);
    // Tests that fail are a failed build with no key.
    rig.flag("xcb-fails");
    assert!(!rig.run("a", &rig.request("Debug", &[]), &no_device).ok());
    assert_eq!(asked(&rig, &first), None);
}

/// A tree that was cleaned after its build is at no inputs, whatever its key.
#[test]
fn a_tree_a_build_cleaned_is_behind() {
    let rig = Rig::new("bp-behind-cleaned");
    rig.build("a");
    let first = native(&rig.build("a")).to_string();
    let mut always = rig.wanted();
    always.always = true;
    rig.run("a", &rig.request("Debug", &["build", "clean"]), &always);
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
}

/// A fill refused before xcodebuild (its service gone since the hit) built nothing, so the tree is where it was.
#[test]
fn a_fill_that_never_ran_leaves_the_tree_where_it_was() {
    let rig = Rig::new("bp-behind-refused");
    rig.build("a");
    rig.repo.write(PROJECT, "p2");
    rig.build("a");
    let second = native(&rig.build("a")).to_string();
    let (cache, env) = lane(&rig);
    let ran = rig.xcodebuilds();
    let refused = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(fill(
            &rig.tools().0,
            &rig.request("Debug", &[]),
            (&env, "other inputs"),
            &cache,
            std::future::ready(()),
        ))
        .unwrap();
    assert!(matches!(refused, Filled::Built(b) if !b.ran));
    assert_eq!(rig.xcodebuilds(), ran);
    assert_eq!(asked(&rig, &second), None);
}

/// An app whose fill fails pays one fill a state, not one a hit.
#[test]
fn a_fill_that_failed_is_not_asked_for_again_until_a_build_ran_in_the_tree() {
    let rig = Rig::new("bp-behind-fails");
    let first = back(&rig);
    rig.flag("xcb-fails");
    assert!(matches!(filled(&rig, &first), Filled::Built(b) if !b.ok));
    assert_eq!(asked(&rig, &first), None);
    rig.repo.write(PROJECT, "broken");
    assert!(!rig.build("a").ok());
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
}

/// A tree another checkout built, one no build kept a line for (an older binary's) and one whose line does not read ask
/// for none: two checkouts of one lane would rebuild it whole in turn.
#[test]
fn a_tree_of_another_checkout_or_of_an_unknown_one_asks_for_no_fill() {
    let rig = Rig::new("bp-behind-other");
    let first = back(&rig);
    let (_, env) = lane(&rig);
    let kept = super::super::times::beside(&env.derived_data, "draftvm-built-at");
    let line = fs::read_to_string(&kept).unwrap();
    let other = rig::request_at(&rig.repo.dir.join("other"), "Debug", &[]);
    built_at::keep(&env.derived_data, &other, Some("x"));
    assert_eq!(asked(&rig, &first), None, "another checkout's");
    fs::write(&kept, "no line").unwrap();
    assert_eq!(asked(&rig, &first), None, "unreadable");
    fs::remove_file(&kept).unwrap();
    assert_eq!(asked(&rig, &first), None, "an older binary's");
    fs::write(&kept, line).unwrap();
    assert_eq!(asked(&rig, &first), Some(Unbuilt::Behind));
}
