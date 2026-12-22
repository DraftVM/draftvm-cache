//! What `record` will not store because it is not sure of it, and what `--build always` replaces.

use super::faults::blobs;
use super::*;

#[test]
fn build_always_replaces_the_pack_it_was_asked_to_bypass() {
    // A pack the agent does not trust (a hand edit the key cannot see), `--build always`,
    // and the next plain lookup served the old product, since the key was held.
    let rig = Rig::new("ap-always-replaces");
    let key = rig.build();
    let always = Request {
        always: true,
        ..rig.req()
    };
    rig.product("binary 2");
    let recorded = rig
        .packs
        .record(&always, &key, &rig.app, &rig.built())
        .expect("recorded");
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.served()["App"], "file 755 binary 2");
}

#[test]
fn a_keyed_input_edited_and_put_back_while_the_build_ran_is_not_stored() {
    // A, B, A: the key made again after the build is the key from before it, and the product is of nobody knows
    // which. The file's times say it was written during the build.
    let rig = Rig::new("ap-aba");
    let key = rig.miss();
    let started = build_start();
    rig.repo.write("ios/Podfile", "pod 2");
    rig.repo.write("ios/Podfile", "pod");
    let recorded = rig.record_at(&key, started);
    assert_eq!(
        recorded,
        Recorded::Skipped {
            why: "ios/Podfile changed after the build started".into()
        }
    );
    // A build started after the edits read the file as it is now.
    let recorded = rig.record(&key);
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
}

#[test]
fn a_product_that_embeds_its_javascript_is_not_stored_under_recipe_rn_and_is_under_recipe_tree() {
    // A Release build of a React Native app holds main.jsbundle, and recipe RN's key holds no JavaScript.
    let rig = Rig::new("ap-jsbundle");
    let key = rig.miss();
    fs::write(rig.app.join("main.jsbundle"), "bundled").expect("the bundle");
    let recorded = rig.record(&key);
    let why = "the product holds main.jsbundle, and its JavaScript is not in the key".to_string();
    assert_eq!(recorded, Recorded::Skipped { why });
    assert!(rig.keys().is_empty());
    super::faults::landed_and_reaped_after_the_grace(&rig, &[]);
    // The same product of a checkout keyed whole: its JavaScript is in the key.
    rig.repo.write("app.json", "{\"expo\": {}}");
    let key = rig.miss();
    assert!(matches!(
        rig.packs.record(&rig.req(), &key, &rig.app, &rig.built()),
        Ok(Recorded::Stored)
    ));
    rig.repo.write("src/App.tsx", "app 2");
    assert_ne!(rig.miss(), key);
}

#[test]
fn a_bundle_with_no_file_is_not_stored_and_facts_of_exactly_the_bound_are() {
    let rig = Rig::new("ap-empty");
    let key = rig.miss();
    let empty = rig.root.join("Empty.app");
    fs::create_dir_all(empty.join("Frameworks")).expect("an empty bundle");
    let recorded = rig
        .packs
        .record(&rig.req(), &key, &empty, &rig.built())
        .expect("recorded");
    assert_eq!(
        recorded,
        Recorded::Skipped {
            why: "the product holds no file".into()
        }
    );
    let facts = "x".repeat(4096);
    let recorded = rig
        .packs
        .record(
            &rig.req(),
            &key,
            &rig.app,
            &Built {
                facts: &facts,
                ..rig.built()
            },
        )
        .expect("recorded");
    assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
    assert_eq!(rig.hit().facts, facts);
}

/// A record of a key already held leaves the first writer's pack as it is; its own product's files, landed first,
/// name no record and go once past the reaper's grace.
#[test]
fn a_record_of_a_key_already_held_keeps_the_held_pack_and_its_own_blobs_name_no_record() {
    let rig = Rig::new("ap-held-lands-nothing");
    let key = rig.build();
    let (before, pack) = (blobs(&rig), rig.hit());
    rig.product("binary 2");
    let held = rig.record(&key);
    assert!(matches!(held, Recorded::Held), "{held:?}");
    assert_eq!(rig.hit().product, pack.product);
    super::faults::landed_and_reaped_after_the_grace(&rig, &before);
    assert_eq!(rig.hit().product, pack.product);
}

#[test]
fn under_recipe_rn_only_a_debug_product_with_no_javascript_bundle_is_stored() {
    // A custom bundle step names its file as it likes, and any configuration but Debug may embed the JavaScript
    // (or its assets) the key leaves out.
    let mut rig = Rig::new("ap-js-names");
    let key = rig.miss();
    for bundle in [
        "index.ios.bundle",
        "main.bundle.js",
        "Main.JSBundle",
        "Frameworks/X.framework/app.HBC",
    ] {
        fs::write(rig.app.join(bundle), "bundled").expect("the bundle");
        let recorded = rig.record(&key);
        let why = format!("the product holds {bundle}, and its JavaScript is not in the key");
        assert_eq!(recorded, Recorded::Skipped { why });
        fs::remove_file(rig.app.join(bundle)).expect("delete");
    }
    rig.target.configuration = "Release".into();
    let key = rig.miss();
    let recorded = rig.record(&key);
    let why = "configuration Release: only a Debug product is sure to hold no JavaScript, which is not in the key";
    assert_eq!(recorded, Recorded::Skipped { why: why.into() });
    assert!(rig.keys().is_empty());
    // A resource bundle is a folder, not a JavaScript bundle: its files are the product's like any other.
    rig.target.configuration = "Debug".into();
    fs::create_dir_all(rig.app.join("Res.bundle")).expect("the folder");
    fs::write(rig.app.join("Res.bundle/Info.plist"), "p").expect("the file");
    rig.build();
}

#[test]
fn a_product_whose_javascript_bundle_is_a_link_is_not_stored_under_recipe_rn() {
    // A bundle step that links the bundle into the product from where it wrote it: JavaScript all the same.
    let rig = Rig::new("ap-jsbundle-link");
    let key = rig.miss();
    std::os::unix::fs::symlink("App", rig.app.join("main.jsbundle")).expect("the link");
    let recorded = rig.record(&key);
    assert_eq!(
        recorded,
        Recorded::Skipped {
            why: "the product holds main.jsbundle, and its JavaScript is not in the key".into()
        }
    );
}

/// A held pack that can no longer be served here (a file its build read outside the key changed) gives way to this
/// build's product. When that product's record is then refused, here because its landed blobs are gone and the
/// product holds other bytes, the key holds no pack, and the reason says the held one was deleted.
#[test]
fn a_record_refused_after_an_unservable_pack_gave_way_says_the_pack_was_deleted() {
    let rig = Rig::new("ap-gave-way-refused");
    rig.repo.write("node_modules/.package-lock.json", "{}");
    rig.repo.write("node_modules/foo/ios/Foo.m", "v1");
    rig.repo.commit();
    build_db(&rig.derived, &[rig.node("node_modules/foo/ios/Foo.m")]);
    let key = rig.build();
    rig.repo.write("node_modules/foo/ios/Foo.m", "v2 hand fix");
    rig.product("binary 2");
    let built = Built {
        boundary: build_start(),
        ..rig.built()
    };
    let held = blobs(&rig);
    let landed = rig.packs.land(&rig.app).expect("landed");
    let ready = rig.packs.ready_record(&rig.req(), &key, &landed, &built);
    for blob in blobs(&rig).into_iter().filter(|b| !held.contains(b)) {
        fs::remove_file(blob).expect("the landed blob");
    }
    fs::write(rig.app.join("App"), "other bytes").expect("the product");
    let recorded = rig
        .packs
        .write_record(&rig.req(), &key, &ready, &built)
        .expect("recorded");
    let Recorded::Skipped { why } = recorded else {
        panic!("{recorded:?}");
    };
    assert!(
        why.starts_with("App holds other bytes than when it landed; the app pack held under the key was deleted"),
        "{why}"
    );
    assert!(rig.keys().is_empty());
}
