//! `XCODE_XCCONFIG_FILE` through the argv filter: xcodebuild reads its file above `-xcconfig` and the command line,
//! `$(inherited)` reaching the `-xcconfig`'s value, so the build reads it as it reads `-xcconfig` and puts its
//! settings after the `-xcconfig`'s in the copy.

use super::*;

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn read_env(
    dir: &std::path::Path,
    args: &[&str],
    env: &str,
) -> (AgentArgs, Result<Vec<String>, String>) {
    let mut a = filter_agent_args(&argv(args));
    a.env_xcconfig = Some(env.to_string());
    let r = a.read_xcconfig(dir, std::path::Path::new("/Dev"), crate::tests::uid());
    (a, r)
}

fn names(a: &AgentArgs) -> Vec<(&str, &str)> {
    a.from_xcconfig
        .iter()
        .map(|x| (x.name.as_str(), x.value.as_str()))
        .collect()
}

/// The environment's file follows the agent's `-xcconfig` in the copy, its owned settings named once in `overridden`
/// as the `-xcconfig`'s are, and a line says xcodebuild runs without it.
#[test]
fn the_environments_xcconfig_follows_the_agents_and_loses_its_owned_settings() {
    let d = crate::tests::scratch("args-xcc-env");
    std::fs::write(d.join("a.xcconfig"), "FOO = xc\nBAR = $(inherited) xcbar\n").unwrap();
    std::fs::write(
        d.join("env.xcconfig"),
        "FOO = env\nBAR = $(inherited) envbar\nCOMPILATION_CACHE_ENABLE_CACHING = NO\nARCHS = x86_64\n",
    )
    .unwrap();
    let (a, r) = read_env(&d, &["build", "-xcconfig", "a.xcconfig"], "env.xcconfig");
    let notes = r.unwrap();
    assert_eq!(
        names(&a),
        [
            ("FOO", "xc"),
            ("BAR", "$(inherited) xcbar"),
            ("FOO", "env"),
            ("BAR", "$(inherited) envbar")
        ]
    );
    assert_eq!(
        a.overridden,
        argv(&["COMPILATION_CACHE_ENABLE_CACHING", "ARCHS"])
    );
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with("XCODE_XCCONFIG_FILE=env.xcconfig is read as -xcconfig is"),
        "{notes:?}"
    );
    let text = a.xcconfig_text(&[]).unwrap();
    assert!(
        text.find("FOO = xc;").unwrap() < text.find("FOO = env;").unwrap(),
        "{text}"
    );
}

/// Without an `-xcconfig` the environment's file alone makes the copy; an absolute path is read where it is.
#[test]
fn the_environments_xcconfig_alone_makes_the_copy() {
    let d = crate::tests::scratch("args-xcc-env-alone");
    std::fs::write(d.join("env.xcconfig"), "FOO = env\n").unwrap();
    let abs = d.join("env.xcconfig").display().to_string();
    let (a, r) = read_env(&d.join("elsewhere"), &["build"], &abs);
    assert_eq!(
        (r.map(|n| n.len()), names(&a)),
        (Ok(1), vec![("FOO", "env")])
    );
    assert!(a.xcconfig_text(&[]).unwrap().contains("FOO = env;"));
}

/// An empty value fails a build in Xcode, which reads the working directory as the file; a file that is not there
/// fails it too: both refuse the build, naming the variable.
#[test]
fn an_environment_xcconfig_xcode_would_fail_refuses_the_build() {
    let d = crate::tests::scratch("args-xcc-env-refused");
    let (_, r) = read_env(&d, &["build"], "");
    assert!(
        r.unwrap_err()
            .starts_with("XCODE_XCCONFIG_FILE is set and empty"),
        "empty"
    );
    let (_, r) = read_env(&d, &["build"], "no-such.xcconfig");
    let e = r.unwrap_err();
    assert!(
        e.starts_with("XCODE_XCCONFIG_FILE=no-such.xcconfig refused: "),
        "{e}"
    );
    assert!(e.contains("cannot be read"), "{e}");
}

/// The default's command-line form, `-OverridingXCConfigPath=<file>` among the agent's arguments, is the default in
/// xcodebuild's argument domain: it replaces the `-xcconfig` the build passes as the stored one does, so it refuses
/// the build, the argument quoted in the line; its other spellings are `tests_names.rs`'s.
#[test]
fn the_defaults_argument_form_refuses_the_build() {
    let mut a = filter_agent_args(&argv(&["build", "-OverridingXCConfigPath=/x/ov.xcconfig"]));
    let (reason, why) = a
        .check(
            std::path::Path::new("."),
            std::path::Path::new("/Dev"),
            crate::tests::uid(),
        )
        .unwrap_err();
    assert_eq!(reason, Reason::XcconfigRefused);
    let mut other = filter_agent_args(&argv(&[
        "build",
        "-IDEBuildingContinueBuildingAfterErrors=YES",
    ]));
    let dir = std::path::Path::new(".");
    assert!(
        other
            .check(dir, std::path::Path::new("/Dev"), crate::tests::uid())
            .is_ok(),
        "another default passes"
    );
    assert_eq!(
        other.kept,
        argv(&["build", "-IDEBuildingContinueBuildingAfterErrors=YES"])
    );
    assert!(
        why.starts_with(
            "\"-OverridingXCConfigPath=/x/ov.xcconfig\" sets the OverridingXCConfigPath user default"
        ),
        "{why}"
    );
}

/// The order of `check`'s refusals: the agent's arguments first, then a stored default, so an agent whose list ends in an
/// option that is not a flag is told that first, `args_refused`, though its user also has the default set.
#[test]
fn a_trailing_option_is_refused_before_a_stored_default() {
    let mut a = filter_agent_args(&argv(&["build", "-sdk"]));
    a.default_xcconfig = Some(StoredDefault {
        path: "/x/ov.xcconfig".into(),
        delete: "defaults delete -g OverridingXCConfigPath".into(),
    });
    let dev = std::path::Path::new("/Dev");
    let (reason, _) = a
        .check(std::path::Path::new("."), dev, crate::tests::uid())
        .unwrap_err();
    assert_eq!(reason, Reason::ArgsRefused);
    a.kept.pop();
    let (reason, line) = a
        .check(std::path::Path::new("."), dev, crate::tests::uid())
        .unwrap_err();
    assert_eq!(reason, Reason::XcconfigRefused);
    assert!(
        line.contains("`defaults delete -g OverridingXCConfigPath`"),
        "{line}"
    );
}

/// A stored default's value is shown quoted, so one of whitespace alone, which `defaults read` prints as `" \n"` and
/// xcodebuild reads as a file of that name in the project's folder, is visible in the line.
#[test]
fn a_stored_defaults_value_is_shown_quoted() {
    let mut a = filter_agent_args(&argv(&["build"]));
    a.default_xcconfig = Some(StoredDefault {
        path: " ".into(),
        delete: "defaults delete com.apple.dt.xcodebuild OverridingXCConfigPath".into(),
    });
    let (reason, line) = a
        .check(
            std::path::Path::new("."),
            std::path::Path::new("/Dev"),
            crate::tests::uid(),
        )
        .unwrap_err();
    assert_eq!(reason, Reason::XcconfigRefused);
    assert!(
        line.starts_with("the OverridingXCConfigPath user default names \" \", which"),
        "{line}"
    );
}
