//! The environment `xcodebuild` runs with, which a config's code reads at build time (ReactCodegen's `Generate Specs`
//! phase requires the config on React Native 0.71 to 0.82) and react-native-config's Ruby reads `ENVFILE` from: a
//! variable a config names is in the key, and one it reads unnamed is no key.

use super::*;

#[test]
fn a_variable_a_config_names_is_in_the_key_so_its_change_is_a_miss() {
    let rig = Rig::new("ap-env-named");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = {dependencies: {x: {platforms: {ios: process.env.NO_X ? null : {}}}}};",
    );
    rig.repo.commit();
    let key = rig.build();
    assert!(rig.is_hit());
    // Built with NO_X set, codegen leaves the library out: another product, so another key.
    rig.set_env("NO_X", Some("1"));
    assert!(!rig.is_hit(), "a variable the config reads changed");
    rig.set_env("NO_X", Some(""));
    assert!(!rig.is_hit(), "set to nothing is not unset");
    rig.set_env("NO_X", None);
    assert_eq!(rig.hit().key, key);
    // A variable no config names moves nothing.
    rig.set_env("SOMETHING_ELSE", Some("1"));
    assert!(rig.is_hit());
}

#[test]
fn react_native_config_s_envfile_is_in_the_key_and_one_naming_a_file_outside_its_reach_is_no_key() {
    let rig = Rig::new("ap-env-envfile");
    rig.repo.write(
        "package-lock.json",
        &LOCK.replace(
            "}\n  }",
            "},\n    \"node_modules/react-native-config\": {\"version\": \"1.5.3\"}\n  }",
        ),
    );
    rig.repo.write(".env", "API=prod");
    rig.repo.write(".env.staging", "API=staging");
    rig.repo.commit();
    let key = rig.build();
    // Its Ruby reads the file ENVFILE names, `.env` when unset: each `.env*` beside the app is keyed (rule 6).
    rig.set_env("ENVFILE", Some(".env.staging"));
    assert_ne!(rig.miss(), key);
    rig.set_env("ENVFILE", None);
    assert_eq!(rig.hit().key, key);
    // A file elsewhere, or one no `.env*` name holds, is no row: no key.
    for elsewhere in ["config/staging.env", "staging.env", ".env.d/staging"] {
        rig.set_env("ENVFILE", Some(elsewhere));
        let Decision::Off { reason, detail } = rig.packs.decide(&rig.req()) else {
            panic!("{elsewhere}: not off");
        };
        assert_eq!(
            (reason, detail),
            (
                PackOff::NoRecipe,
                format!(
                    "ENVFILE names {elsewhere}, which is no .env file beside the app the key holds"
                )
            )
        );
    }
}

#[test]
fn a_variable_a_doubtful_config_names_is_in_the_key_under_recipe_tree_too() {
    // The environment read inside a template's substitution: no string the grammar knows, so a doubt (the whole
    // tree), and NO_X named. Recipe tree keys no environment of its own, so the named variable is a field of the key
    // under it as under recipe RN: its change is a miss, never the tree's hit.
    let rig = Rig::new("ap-env-tree");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = {dependencies: {x: {platforms: {ios: `${process.env.NO_X}` === '1' ? null : {}}}}};",
    );
    rig.repo.commit();
    let (_, keyed) = rig.packs.keyed(&rig.req()).expect("a key");
    assert_eq!(keyed.recipe, crate::apppack::key::Recipe::Tree);
    let key = rig.build();
    assert!(rig.is_hit());
    rig.set_env("NO_X", Some("1"));
    assert!(!rig.is_hit(), "a variable the config reads changed");
    rig.set_env("NO_X", None);
    assert_eq!(rig.hit().key, key);
}
