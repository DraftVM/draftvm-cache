//! A name as xcodebuild reads it on the command line, a setting's and a user default's: whitespace and the zero-width
//! space around it trimmed, and cut at a `[`, so `" FOO=1"`, `"FOO =1"`, a tab, a newline or a U+200B beside it, and
//! `"FOO[x=1"` each set `FOO`, and `"- OverridingXCConfigPath=x"` sets that default. The filter, the defaults the
//! agent sets, the `OTHER_SWIFT_FLAGS` merge and the default's argument form read the name the same way.

use super::*;

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Each spelling of a setting the build owns is removed and named by its bare name, never passed for the agent's value
/// to stand or to lose to ours unnamed.
#[test]
fn an_owned_setting_spelled_with_whitespace_or_a_bracket_is_removed_and_named() {
    for (arg, name) in [
        (
            " CLANG_ENABLE_COMPILE_CACHE=NO",
            "CLANG_ENABLE_COMPILE_CACHE",
        ),
        (
            "CLANG_ENABLE_COMPILE_CACHE[x=NO",
            "CLANG_ENABLE_COMPILE_CACHE",
        ),
        (
            "SWIFT_ENABLE_COMPILE_CACHE =NO",
            "SWIFT_ENABLE_COMPILE_CACHE",
        ),
        (
            " COMPILATION_CACHE_PLUGIN_PATH=/agent/plugin.dylib",
            "COMPILATION_CACHE_PLUGIN_PATH",
        ),
        (
            "\tCOMPILATION_CACHE_ENABLE_CACHING=NO",
            "COMPILATION_CACHE_ENABLE_CACHING",
        ),
        ("\nARCHS=x86_64", "ARCHS"),
        ("ARCHS[sdk=iphonesimulator*]=x86_64", "ARCHS"),
        (
            "\u{200b}CLANG_ENABLE_COMPILE_CACHE=NO",
            "CLANG_ENABLE_COMPILE_CACHE",
        ),
        (
            "COMPILATION_CACHE_PLUGIN_PATH\u{200b}=/agent/plugin.dylib",
            "COMPILATION_CACHE_PLUGIN_PATH",
        ),
        (" \u{200b}\t ARCHS \u{200b}=x86_64", "ARCHS"),
    ] {
        let a = filter_agent_args(&argv(&["build", arg]));
        assert_eq!(
            (a.kept, a.overridden),
            (argv(&["build"]), argv(&[name])),
            "{arg:?}"
        );
    }
}

/// The agent's `OTHER_SWIFT_FLAGS` and a default it sets are read by the same name: a spaced `OTHER_SWIFT_FLAGS` is
/// merged into ours, and a spaced `DEBUG_INFORMATION_FORMAT` is the agent's, so ours yields.
#[test]
fn the_swift_flags_and_a_default_spelled_with_whitespace_are_the_agents() {
    let a = filter_agent_args(&argv(&[" OTHER_SWIFT_FLAGS=-DA"]));
    assert_eq!(a.swift_flags.as_deref(), Some("-DA"));
    assert_eq!(a.overridden, argv(&["OTHER_SWIFT_FLAGS"]));
    let a = filter_agent_args(&argv(&[" DEBUG_INFORMATION_FORMAT=dwarf-with-dsym"]));
    let ours = vec![("DEBUG_INFORMATION_FORMAT".to_string(), "dwarf".to_string())];
    assert_eq!(yield_defaults(ours, &a), vec![]);
}

/// The `OverridingXCConfigPath` default's argument form, read by the same reader after its one `-`: each spelling
/// xcodebuild takes as the default, a space, two, a tab, a no-break space or a zero-width space beside the name,
/// refuses the build with the default's line; every other argument naming it in any case, a value too, refuses as
/// well, with a line saying it may set it, since a spelling the reader misses would outrank the build's settings
/// unnamed and a doubt refuses. Lowercase, `--` and a space before the dash are not the default to xcodebuild, and
/// refused all the same. The default's line says to pass the file with `-xcconfig`; a doubt's, which may name a
/// scheme or a path and no file, to rename the thing so it does not hold that word.
#[test]
fn the_default_in_each_spelling_xcodebuild_reads_refuses_and_any_other_naming_it_too() {
    let refused = |args: &[&str]| {
        let mut a = filter_agent_args(&argv(args));
        a.check(Path::new("."), Path::new("/Dev"), crate::tests::uid())
            .unwrap_err()
    };
    for arg in [
        "-OverridingXCConfigPath =/x/ov.xcconfig",
        "-OverridingXCConfigPath  =/x/ov.xcconfig",
        "-OverridingXCConfigPath\t=/x/ov.xcconfig",
        "-OverridingXCConfigPath\u{a0}=/x/ov.xcconfig",
        "-OverridingXCConfigPath\u{200b}=/x/ov.xcconfig",
        "- OverridingXCConfigPath=/x/ov.xcconfig",
        "-\u{200b}OverridingXCConfigPath=/x/ov.xcconfig",
        "-OverridingXCConfigPath= ",
    ] {
        let (reason, line) = refused(&["build", arg]);
        assert_eq!(reason, Reason::XcconfigRefused, "{arg:?}");
        let want = format!("{arg:?} sets the OverridingXCConfigPath user default");
        assert!(line.starts_with(&want), "{line}");
        assert!(line.ends_with(": pass the file with -xcconfig"), "{line}");
    }
    // The second argument of each names it.
    for args in [
        &["build", "-overridingxcconfigpath=/x/ov.xcconfig"][..],
        &["build", "--OverridingXCConfigPath=/x/ov.xcconfig"],
        &["build", " -OverridingXCConfigPath=/x/ov.xcconfig"],
        &[
            "build",
            "-OverridingXCConfigPath",
            "/x/ov.xcconfig",
            "-quiet",
        ],
        &["build", "OTHER_LDFLAGS=-L/x/OVERRIDINGXCCONFIGPATH"],
        &["-resultBundlePath", "/x/OverridingXCConfigPath.xcresult"],
    ] {
        let (reason, line) = refused(args);
        assert_eq!(reason, Reason::XcconfigRefused, "{args:?}");
        let want = format!("{:?} names OverridingXCConfigPath", args[1]);
        assert!(line.starts_with(&want), "{line}");
        assert!(
            line.ends_with(": rename it so it does not hold that word"),
            "{line}"
        );
    }
}
