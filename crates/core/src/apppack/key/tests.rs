//! The key: what moves it and what does not. Checkouts are folders of files with rows made by hand, so no git runs.

use super::*;
use crate::apppack::manifest::Mode;
pub(super) use crate::apppack::testrepo::{ns, target, LOCK, PACKAGE_JSON};
use crate::apppack::{process_env, Target};
use crate::buildcache::Namespace;
use std::fs;
use std::path::PathBuf;

/// A checkout on disk and its manifest; each row's id is the SHA-256 of its bytes.
pub(super) fn checkout(name: &str, files: &[(&str, &str)]) -> Manifest {
    let root = crate::tests::temp(name);
    let _ = fs::remove_dir_all(&root);
    let mut rows = Vec::new();
    for (path, body) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("the folder");
        fs::write(full, body).expect("the file");
        rows.push(Row {
            path: path.to_string(),
            id: format!("{:x}", Sha256::digest(body.as_bytes())),
            mode: Mode::File,
        });
    }
    rows.sort();
    Manifest { root, rows }
}

/// A React Native checkout: its `package.json`, its lockfile and the install's marker, then `extra`.
pub(super) fn rn_with(name: &str, extra: &[(&str, &str)]) -> Manifest {
    let base = [
        ("package.json", PACKAGE_JSON),
        ("package-lock.json", LOCK),
        ("node_modules/.package-lock.json", "installed"),
    ];
    checkout(name, &[&base[..], extra].concat())
}

pub(super) fn rn_app(name: &str, app_tsx: &str, podfile: &str) -> Manifest {
    rn_with(name, &[("ios/Podfile", podfile), ("src/App.tsx", app_tsx)])
}

/// The key over the manifest's own rows: what `keyed` makes before it adds the ignored files git lists for it.
pub(super) fn keyed_of(
    manifest: &Manifest,
    ns: &Namespace,
    toolchain: &str,
    target: &Target,
) -> Keyed {
    let req = Request {
        ns,
        toolchain,
        target,
        checkout: &PathBuf::new(),
        always: false,
        env: &process_env,
    };
    let (recipe, chosen, _) = native_inputs(manifest).expect("the inputs");
    key_of(&req, recipe, chosen.rows, &Default::default())
}

pub(super) fn key(manifest: &Manifest) -> String {
    keyed_of(manifest, &ns(), "tools", &target())
        .key
        .to_string()
}

pub(super) fn paths(keyed: &Keyed) -> Vec<&str> {
    keyed.inputs.iter().map(|r| r.path.as_str()).collect()
}

#[test]
fn a_javascript_edit_leaves_a_react_native_app_s_key_and_a_native_edit_moves_it() {
    let base = keyed_of(&rn_app("key-rn-a", "one", "pod"), &ns(), "tools", &target());
    assert_eq!(base.recipe, Recipe::ReactNative);
    assert_eq!(
        paths(&base),
        [
            "ios/Podfile",
            "node_modules/.package-lock.json",
            "package-lock.json",
            "package.json"
        ]
    );
    assert_eq!(key(&rn_app("key-rn-b", "two", "pod")), base.key.to_string());
    assert_ne!(
        key(&rn_app("key-rn-c", "one", "pod 2")),
        base.key.to_string()
    );
    assert!(
        base.key.as_str().len() == 64 && base.key.as_str().bytes().all(|b| b.is_ascii_hexdigit())
    );
}

#[test]
fn an_app_with_no_react_native_in_a_lockfile_is_keyed_by_every_file() {
    let files = |app: &'static str| {
        [
            ("App.xcodeproj/project.pbxproj", "p"),
            ("Sources/App.swift", app),
            ("README.md", "r"),
        ]
    };
    let a = keyed_of(
        &checkout("key-tree-a", &files("one")),
        &ns(),
        "tools",
        &target(),
    );
    assert_eq!((a.recipe, a.inputs.len()), (Recipe::Tree, 3));
    assert_ne!(
        key(&checkout("key-tree-b", &files("two"))),
        a.key.to_string()
    );
    // The content is keyed, never where or when: the same tree in another folder is the same key (a twin, a revert).
    assert_eq!(
        key(&checkout("key-tree-c", &files("one"))),
        a.key.to_string()
    );
}

#[test]
fn every_part_of_the_namespace_the_toolchain_and_the_target_is_in_the_key() {
    let m = rn_app("key-fields", "one", "pod");
    let base = key(&m);
    let with = |ns: Namespace, tools: &str, target: Target| {
        keyed_of(&m, &ns, tools, &target).key.to_string()
    };
    let device = |device_type: &str, runtime: &str| Target {
        destination: Destination::Simulator {
            device_type: device_type.into(),
            runtime: runtime.into(),
        },
        ..target()
    };
    let others = [
        with(
            Namespace {
                app: "other".into(),
                ..ns()
            },
            "tools",
            target(),
        ),
        with(
            Namespace {
                xcode_build: "27A9275".into(),
                ..ns()
            },
            "tools",
            target(),
        ),
        with(
            Namespace {
                env_digest: "f".repeat(64),
                ..ns()
            },
            "tools",
            target(),
        ),
        with(ns(), "tools 2", target()),
        with(
            ns(),
            "tools",
            Target {
                scheme: "Other".into(),
                ..target()
            },
        ),
        with(
            ns(),
            "tools",
            Target {
                configuration: "Release".into(),
                ..target()
            },
        ),
        with(
            ns(),
            "tools",
            Target {
                archs: "x86_64".into(),
                ..target()
            },
        ),
        with(ns(), "tools", device("iPad-Pro", "iOS-27-2")),
        with(ns(), "tools", device("iPhone-17", "iOS-26-4")),
        // A field's bytes never slide into its neighbour.
        with(ns(), "tools", device("iPhone-17i", "OS-27-2")),
        with(
            Namespace {
                app: "ap".into(),
                xcode_build: "p27B52".into(),
                ..ns()
            },
            "tools",
            target(),
        ),
    ];
    let distinct: std::collections::BTreeSet<&String> = others.iter().chain([&base]).collect();
    assert_eq!(distinct.len(), others.len() + 1);
    assert_eq!(with(ns(), "tools", target()), base);
}

#[test]
fn the_target_s_digest_is_the_key_without_the_inputs() {
    let (a, b) = (
        rn_app("key-target-a", "one", "pod"),
        rn_app("key-target-b", "one", "pod 2"),
    );
    let (ka, kb) = (
        keyed_of(&a, &ns(), "tools", &target()),
        keyed_of(&b, &ns(), "tools", &target()),
    );
    assert_eq!(ka.target, kb.target);
    assert_ne!(ka.key, kb.key);
    assert_ne!(keyed_of(&a, &ns(), "tools 2", &target()).target, ka.target);
}

#[test]
fn fields_are_hashed_behind_their_lengths() {
    // sha256 of each field's length as 8 little-endian bytes, then the field (python3: struct.pack('<Q', n)).
    assert_eq!(
        fields(&["ab", "c"]),
        "43ee655579de01ca739b3f95c1c2d3f46d353b2c0df818064ea594506cdb2617"
    );
    assert_eq!(
        fields(&["a", "bc"]),
        "9a8acca1b6c6c0befd3fbc756aed625da998c998f7252e738c4ef061906b9b21"
    );
    assert_eq!(
        fields(&[]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn a_file_a_link_and_a_submodule_of_one_id_are_three_digests() {
    let row = |mode| {
        [Row {
            path: "x".into(),
            id: "1".repeat(40),
            mode,
        }]
    };
    let all = [Mode::File, Mode::Exec, Mode::Link, Mode::Gitlink].map(|m| digest(&row(m)));
    let distinct: std::collections::BTreeSet<&String> = all.iter().collect();
    assert_eq!(distinct.len(), 4);
}

#[test]
fn a_config_is_read_up_to_the_bound_and_one_byte_past_it_is_refused() {
    let dir = crate::tests::temp("key-bound");
    fs::create_dir_all(&dir).expect("the folder");
    let file = |len: u64| {
        let path = dir.join(format!("f{len}"));
        fs::File::create(&path)
            .and_then(|f| f.set_len(len))
            .expect("a sparse file");
        path
    };
    // 64 MiB, from real lockfile sizes, not from the code's constant.
    assert_eq!(
        read_bounded(&file(64 << 20), "at").map(|b| b.len()),
        Ok(64 << 20)
    );
    assert_eq!(
        read_bounded(&file((64 << 20) + 1), "past"),
        Err("past is larger than 67108864 bytes".to_string())
    );
}

#[test]
fn the_recipe_is_in_the_key_so_the_same_rows_under_another_recipe_are_another_key() {
    let m = rn_app("key-recipe", "one", "pod");
    let req = Request {
        ns: &ns(),
        toolchain: "tools",
        target: &target(),
        checkout: &PathBuf::new(),
        always: false,
        env: &process_env,
    };
    let (rn, tree) = (
        key_of(
            &req,
            Recipe::ReactNative,
            m.rows.clone(),
            &Default::default(),
        ),
        key_of(&req, Recipe::Tree, m.rows.clone(), &Default::default()),
    );
    assert_ne!(rn.key, tree.key);
    assert_eq!((rn.target, rn.inputs), (tree.target, tree.inputs));
}

/// The key space moves with what a key's record holds: since v3 a pack's installed list carries each file's data
/// stream and hash and the recording checkout, which a v2 binary misreads, and the store's layout stays `v1` because
/// that list is read only under its own key. A change to the list's format moves this string again.
#[test]
fn the_key_s_version_is_the_one_whose_installed_list_holds_streams() {
    assert_eq!(VERSION, "draftvm-app-pack-v3");
}
