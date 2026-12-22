//! The environment a config's code reads at build time (`Request::env`) is the one `xcodebuild` is given: the runner's
//! own variables over the shell's, and `XCODE_XCCONFIG_FILE` unset. A key that read the shell's would serve an app
//! built under another value of a variable the runner sets.

use super::*;

/// A config that names a variable the runner sets itself: two builds under two values of it are two keys, though the
/// shell's environment is the same, and each value's build is served only to its own.
#[test]
fn a_variable_a_config_names_is_read_as_xcodebuild_gets_it() {
    let rig = Rig::new("bp-env-runner");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = {dependencies: {x: {platforms: {ios: process.env.CP_HOME_DIR ? null : {}}}}};",
    );
    rig.repo.commit();
    let home = |dir: &'static str| {
        move |env: &mut Env| {
            env.vars.retain(|(name, _)| name != "CP_HOME_DIR");
            env.vars.push(("CP_HOME_DIR".into(), dir.into()));
        }
    };
    let req = rig.request("Debug", &[]);
    let first = rig.run_with("a", &req, &rig.wanted(), home("/pods/a"));
    assert_eq!(built(&first).1, &Packed::Stored);
    let other = rig.run_with("a", &req, &rig.wanted(), home("/pods/b"));
    assert!(
        other.build.is_some(),
        "served the app built under another CP_HOME_DIR: {:?}",
        other.pack
    );
    assert_eq!(built(&other).0, &Why::Missed(Miss::NoPack));
    served(&rig.run_with("a", &req, &rig.wanted(), home("/pods/a")));
    assert_eq!((rig.xcodebuilds(), rig.keys()), (2, 2));
}

/// Two sessions of the same request, two terminal tabs or two agent sessions, differ in what identifies them
/// (`TERM_SESSION_ID`, the harness's `CLAUDE_CODE_*`): one key, and the second is served the first's pack.
#[test]
fn two_sessions_that_differ_only_in_terminal_and_harness_variables_share_a_pack() {
    let rig = Rig::new("bp-env-sessions");
    let session = |tab: &str, agent: &str| {
        let mut wanted = rig.wanted();
        wanted.environment.extend([
            ("TERM_SESSION_ID".into(), tab.into()),
            ("CLAUDE_CODE_SESSION_ID".into(), agent.into()),
        ]);
        wanted
    };
    let req = rig.request("Debug", &[]);
    let first = rig.run("a", &req, &session("w0t0p0:AAAA", "1111"));
    assert_eq!(built(&first).1, &Packed::Stored);
    let other = rig.run("b", &req, &session("w0t1p0:BBBB", "2222"));
    served(&other);
    let key = |o: &Outcome| o.to_json()["pack"]["key"].clone();
    assert_eq!(key(&first), key(&other));
    assert_eq!(rig.xcodebuilds(), 1);
}

/// A variable not on the list, a credential among them, is still the request's: another value, another key.
#[test]
fn a_variable_not_on_the_list_is_another_key() {
    let rig = Rig::new("bp-env-token");
    let with = |token: &str| {
        let mut wanted = rig.wanted();
        wanted
            .environment
            .push(("CODEARTIFACT_AUTH_TOKEN".into(), token.into()));
        wanted
    };
    let req = rig.request("Debug", &[]);
    let first = rig.run("a", &req, &with("t1"));
    let other = rig.run("b", &req, &with("t2"));
    assert!(other.build.is_some(), "served across another token");
    let key = |o: &Outcome| o.to_json()["pack"]["key"].clone();
    assert_ne!(key(&first), key(&other));
}

/// A listed variable that a config names is read into the key all the same (the config's environment digest): two
/// values, two keys.
#[test]
fn a_listed_variable_a_config_names_stays_in_the_key() {
    let rig = Rig::new("bp-env-named-listed");
    rig.repo.write(
        "react-native.config.js",
        "module.exports = {dependencies: {x: {platforms: {ios: process.env.TERM_SESSION_ID ? null : {}}}}};",
    );
    rig.repo.commit();
    let tab = |id: &str| {
        let mut wanted = rig.wanted();
        wanted
            .environment
            .push(("TERM_SESSION_ID".into(), id.into()));
        wanted
    };
    let req = rig.request("Debug", &[]);
    let first = rig.run("a", &req, &tab("w0t0p0:AAAA"));
    let other = rig.run("b", &req, &tab("w0t1p0:BBBB"));
    assert!(
        other.build.is_some(),
        "served across a variable the config names"
    );
    let key = |o: &Outcome| o.to_json()["pack"]["key"].clone();
    assert_ne!(key(&first), key(&other));
}
