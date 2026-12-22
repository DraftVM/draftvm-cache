//! What `check` refuses of the agent's options: a dash-option that is not a flag ending the agent's arguments, since
//! xcodebuild may take what the build passes next, its first setting, as the value, and `-action`, an action the
//! build would read as an option's value.

use super::tests_values::{FLAGS_27B52, HELP_27B52};
use super::*;

/// The build's own options, removed with whatever follows them.
const OWNED: [&str; 3] = [
    "-derivedDataPath",
    "-packageCachePath",
    "-clonedSourcePackagesDirPath",
];

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn check(args: &[&str]) -> (AgentArgs, Result<Vec<String>, (Reason, String)>) {
    let mut a = filter_agent_args(&argv(args));
    let r = a.check(Path::new("."), Path::new("/Dev"), crate::tests::uid());
    (a, r)
}

/// Each flag passes, and so do a `-name=value` default and a `:` form. The line is one for all, read from `FLAGS`
/// alone.
#[test]
fn a_trailing_option_that_is_not_a_flag_refuses_the_build_and_a_flag_passes() {
    for last in [
        "-IDEBuildOperationMaxNumberOfConcurrentCompileTasks",
        "-IDEPackageSupportUseBuiltinSCM",
        "-aNewXcodesOption",
        "-",
    ] {
        let (_, r) = check(&["build", "-quiet", last]);
        let (reason, line) = r.unwrap_err();
        assert_eq!(reason, Reason::ArgsRefused, "{last}");
        assert!(
            line.starts_with(&format!("{last} ends your arguments")),
            "{line}"
        );
        let (_, before_actions) = check(&[last, "build", "test"]);
        assert_eq!(before_actions.unwrap_err().1, line, "{last}");
    }
    let (_, r) = check(&["test", "-only-testing", "-IDEPackageSupportUseBuiltinSCM"]);
    assert_eq!(r.unwrap_err().0, Reason::ArgsRefused);
    for flag in FLAGS_27B52 {
        assert_eq!(check(&["build", flag]).1, Ok(vec![]), "{flag}");
    }
    for form in [
        "-IDEBuildOperationMaxNumberOfConcurrentCompileTasks=4",
        "-only-testing:App/T/t",
        "-skip-testing:App/T",
    ] {
        assert_eq!(check(&["test", form]).1, Ok(vec![]), "{form}");
    }
}

/// The one valid list the rule refuses: `-test-enumeration-output-path -`, whose `-` is standard output (`man
/// xcodebuild`, `[path | -]`), left last is a lone dash that may be read as an option; ended with another argument, it
/// passes.
#[test]
fn a_value_spelled_as_a_lone_dash_left_last_is_refused() {
    let (_, r) = check(&[
        "test",
        "-enumerate-tests",
        "-test-enumeration-output-path",
        "-",
    ]);
    let (reason, line) = r.unwrap_err();
    assert_eq!(reason, Reason::ArgsRefused);
    assert!(line.starts_with("- ends your arguments"), "{line}");
    let (_, r) = check(&[
        "test",
        "-test-enumeration-output-path",
        "-",
        "-enumerate-tests",
    ]);
    assert_eq!(r, Ok(vec![]));
}

/// Each option ending the arguments refuses the build with a line naming it, `off (args_refused)`; with a value after
/// it, an action's name included, the build goes on. The build's own options are removed with what follows them, so
/// nothing takes our setting; a trailing `-xcconfig` is `read_xcconfig`'s refusal, `off (xcconfig_refused)`, and
/// `-action` is refused wherever it stands (`the_action_option_is_refused_for_a_bare_action`).
#[test]
fn an_option_that_takes_a_value_and_ends_the_arguments_refuses_the_build() {
    for option in HELP_27B52 {
        let (a, ends) = check(&["build", "-quiet", option]);
        if OWNED.contains(&option) {
            assert_eq!((ends, a.overridden), (Ok(vec![]), vec![option.to_string()]));
            continue;
        }
        if option == "-xcconfig" {
            let (reason, line) = ends.unwrap_err();
            assert_eq!(reason, Reason::XcconfigRefused);
            assert!(line.starts_with("-xcconfig names no file"), "{line}");
            continue;
        }
        if option == "-action" {
            assert_eq!(ends.unwrap_err().0, Reason::ArgsRefused);
            continue;
        }
        let (reason, line) = ends.unwrap_err();
        assert_eq!(reason, Reason::ArgsRefused, "{option}");
        assert!(
            line.starts_with(&format!("{option} ends your arguments")),
            "{line}"
        );
        let (_, before_actions) = check(&["-quiet", option, "build", "test"]);
        assert_eq!(before_actions, Ok(vec![]), "{option}");
        let (_, given) = check(&["build", option, "v", "-quiet"]);
        assert_eq!(given, Ok(vec![]), "{option}");
    }
}

/// What follows the option, once the build has taken its own options out, is what xcodebuild pairs it with: the
/// build's own option or `-xcconfig` after it leaves it with none, and a setting after it is its value. A `:` form is
/// one argument, and the line is the whole reason.
#[test]
fn an_option_left_last_by_the_filter_refuses_and_a_colon_form_passes() {
    for after in [&["ARCHS=x86_64"][..], &["OTHER_SWIFT_FLAGS=-DA"]] {
        let mut args = vec!["-sdk"];
        args.extend(after);
        assert_eq!(check(&args).1, Ok(vec![]), "{args:?}");
    }
    for after in [
        &["-derivedDataPath", "/x"][..],
        &["-xcconfig", "a.xcconfig"],
    ] {
        let mut args = vec!["-sdk"];
        args.extend(after);
        let (_, r) = check(&args);
        assert_eq!(r.unwrap_err().0, Reason::ArgsRefused, "{args:?}");
    }
    let (_, r) = check(&["test", "-only-testing:App/T/t"]);
    assert_eq!(r, Ok(vec![]));
    let (_, r) = check(&["-sdk"]);
    assert_eq!(
        r.unwrap_err().1,
        "-sdk ends your arguments, actions aside, and is not one of xcodebuild's flags, so it may take what the build \
         passes next, its -xcconfig or its first setting, as its value: give an option its value after it, write a \
         user default as -name=value (xcodebuild refuses -name value), or put a flag a newer Xcode added before \
         another of your options"
    );
}

/// `-action <name>` is an action to xcodebuild (`-action clean` shows clean's settings) that the build reads as the
/// option's value, so the archive's dSYM line would miss `-action archive`: it is refused wherever it stands, an
/// option's value or not, `off (args_refused)`, the line saying to give the action as a bare word. `-action=clean` is
/// a user default xcodebuild leaves alone (it shows build's settings), and passes.
#[test]
fn the_action_option_is_refused_for_a_bare_action() {
    let line = "-action names the action as its value, which the build reads only as a bare word: give the action \
                alone, archive in place of -action archive";
    for args in [
        &["-action", "archive"][..],
        &["build", "-action", "clean", "-quiet"],
        &["-only-testing", "-action", "archive"],
        &["build", "-quiet", "-action"],
    ] {
        let (_, r) = check(args);
        assert_eq!(r, Err((Reason::ArgsRefused, line.to_string())), "{args:?}");
    }
    assert_eq!(check(&["build", "-action=clean"]).1, Ok(vec![]));
}
