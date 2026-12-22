//! The readers against their reference: what `scans.py`, `configreader.py` and `rockconfig.py` answered for seeded
//! random texts, the tables' configs and the review fixtures (`golden.py` writes them into the golden file), case for
//! case.

use super::tests::golden;
use super::*;
use serde_json::Value;

/// Every lockfile the recipe reads, by name (`manifest/hidden.rs`' markers).
const LOCKFILES: [&str; 5] = [
    "bun.lock",
    "bun.lockb",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
];

#[test]
fn a_lockfile_names_a_package_exactly_when_the_reference_says_so() {
    let golden = golden();
    let cases = golden["lock_names"].as_array().expect("cases");
    assert!(cases.len() > 1800);
    let mut yes = BTreeMap::new();
    for case in cases {
        let text = case[0].as_str().expect("text");
        // Each text read as each lockfile: [react-native, react-native-config, expo]; one the reference left out
        // answered no for all three.
        let by = case[1].as_object().expect("by lockfile");
        for file in LOCKFILES {
            let got = ["react-native", "react-native-config", "expo"]
                .map(|n| lock::names(file, text.as_bytes(), n));
            let want: Vec<bool> = by.get(file).map_or(vec![false; 3], |a| {
                let bools = a.as_array().expect("answers").iter();
                bools.map(|b| b.as_bool().expect("bool")).collect()
            });
            assert_eq!(got.to_vec(), want, "{file}: {text:?}");
            *yes.entry(file).or_insert(0) += got.iter().filter(|&&b| b).count();
        }
    }
    // Every format answers yes somewhere, so a port that said no for one would not pass.
    assert!(yes.len() == 5 && yes.values().all(|&n| n >= 3), "{yes:?}");
}

#[test]
fn a_config_is_read_exactly_as_the_reference_reads_it() {
    // Each text's answer as `configreader.py`'s `read` gives it: the doubts and refusals with their lines, the
    // environment variables, project.ios.sourceDir, the places checked against the checkout, the packages resolved.
    let golden: Value =
        serde_json::from_str(include_str!("../../../testdata/apppack/config-golden.json"))
            .expect("the golden file");
    let cases = golden["config"].as_array().expect("cases");
    let mut kinds = BTreeMap::new();
    for case in cases {
        let text = case[0].as_str().expect("text");
        let got = super::strict::tests::answer(&super::strict::read(text));
        let want = &case[1];
        for field in [
            "doubts", "offs", "env", "sd", "places", "podspecs", "resolves",
        ] {
            assert_eq!(got[field], want[field], "{field} of {text:?}");
        }
        *kinds
            .entry(got["kind"].as_str().expect("kind").to_string())
            .or_insert(0) += 1;
    }
    // Every kind of answer, many times, so a port that gave one answer for all would not pass.
    assert!(cases.len() > 5000, "{}", cases.len());
    assert!(
        kinds.values().all(|&n| n > 100) && kinds.len() == 3,
        "{kinds:?}"
    );
}

#[test]
fn a_rock_config_is_read_exactly_as_the_reference_reads_it() {
    // `rockconfig.py`'s `rock`: the doubt as a string, or [root, sourceDir, has an ios platform].
    let golden = golden();
    let cases = golden["rock"].as_array().expect("cases");
    let mut read = 0;
    for case in cases {
        let text = case[0].as_str().expect("text");
        let got = match rock::rock(text) {
            Err(why) => Value::String(why),
            Ok(r) => serde_json::json!([r.root, r.source_dir, r.ios]),
        };
        read += usize::from(got.is_array());
        assert_eq!(got, case[1], "{text:?}");
    }
    assert!(cases.len() > 800 && read >= 3, "{read}");
}
