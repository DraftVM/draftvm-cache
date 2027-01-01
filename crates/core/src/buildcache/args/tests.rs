//! The argv filter: what the build owns is removed and named once, `clean` passes, and the agent's
//! `OTHER_SWIFT_FLAGS` is merged into ours.

use super::*;

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn filtered(v: &[&str]) -> (Vec<String>, Vec<String>) {
    let a = filter_agent_args(&argv(v));
    (a.kept, a.overridden)
}

#[test]
fn the_agent_loses_the_flags_the_build_owns_and_keeps_clean() {
    let (kept, over) = filtered(&[
        "-derivedDataPath",
        "x",
        "clean",
        "build",
        "COMPILATION_CACHE_CAS_PATH=/y",
        "-scheme",
        "S",
    ]);
    assert_eq!(kept, argv(&["clean", "build", "-scheme", "S"]));
    assert_eq!(
        over,
        argv(&["-derivedDataPath", "COMPILATION_CACHE_CAS_PATH"])
    );
}

#[test]
fn every_owned_option_and_setting_is_removed_and_named_once() {
    let (kept, over) = filtered(&[
        "-packageCachePath",
        "/p",
        "-quiet",
        "-clonedSourcePackagesDirPath",
        "/c",
        "COMPILATION_CACHE_ENABLE_CACHING=NO",
        "SWIFT_ENABLE_PREFIX_MAPPING=NO",
        "CLANG_ENABLE_PREFIX_MAPPING=NO",
        "SWIFT_ENABLE_PROJECT_PREFIX_MAPPING=NO",
        "CLANG_ENABLE_PROJECT_PREFIX_MAPPING=NO",
        "SWIFT_OTHER_PREFIX_MAPPINGS=/a=/b",
        "CLANG_OTHER_PREFIX_MAPPINGS=/a=/b",
        "CLANG_ENABLE_COMPILE_CACHE=NO",
        "SWIFT_ENABLE_COMPILE_CACHE=NO",
        "COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES",
        "COMPILATION_CACHE_ENABLE_STRICT_CAS_ERRORS=YES",
        "COMPILATION_CACHE_LIMIT_SIZE=1G",
        "COMPILATION_CACHE_PLUGIN_PATH=/p.dylib",
        "COMPILATION_CACHE_ENABLE_DETACHED_KEY_QUERIES=YES",
        "COMPILATION_CACHE_REMOTE_SUPPORTED_LANGUAGES=c",
        // A setting no Xcode we read has: every COMPILATION_CACHE_ setting but the two is the build's.
        "COMPILATION_CACHE_A_FUTURE_ONE=1",
        "COMPILATION_CACHE_ENABLE_PLUGIN=NO",
        "COMPILATION_CACHE_VALIDATE_POST_BUILD=YES",
        "OTHER_SWIFT_FLAGS=-Onone",
        "OTHER_CFLAGS=-DX",
        "-packageCachePath",
        "/q",
        "test",
        "-derivedDataPath",
    ]);
    assert_eq!(
        kept,
        argv(&[
            "-quiet",
            "COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS=YES",
            "COMPILATION_CACHE_VALIDATE_POST_BUILD=YES",
            "OTHER_CFLAGS=-DX",
            "test"
        ])
    );
    assert_eq!(
        over,
        argv(&[
            "-packageCachePath",
            "-clonedSourcePackagesDirPath",
            "COMPILATION_CACHE_ENABLE_CACHING",
            "SWIFT_ENABLE_PREFIX_MAPPING",
            "CLANG_ENABLE_PREFIX_MAPPING",
            "SWIFT_ENABLE_PROJECT_PREFIX_MAPPING",
            "CLANG_ENABLE_PROJECT_PREFIX_MAPPING",
            "SWIFT_OTHER_PREFIX_MAPPINGS",
            "CLANG_OTHER_PREFIX_MAPPINGS",
            "CLANG_ENABLE_COMPILE_CACHE",
            "SWIFT_ENABLE_COMPILE_CACHE",
            "COMPILATION_CACHE_ENABLE_STRICT_CAS_ERRORS",
            "COMPILATION_CACHE_LIMIT_SIZE",
            "COMPILATION_CACHE_PLUGIN_PATH",
            "COMPILATION_CACHE_ENABLE_DETACHED_KEY_QUERIES",
            "COMPILATION_CACHE_REMOTE_SUPPORTED_LANGUAGES",
            "COMPILATION_CACHE_A_FUTURE_ONE",
            "COMPILATION_CACHE_ENABLE_PLUGIN",
            "OTHER_SWIFT_FLAGS",
            "-derivedDataPath",
        ])
    );
}

#[test]
fn clean_passes_through_and_is_not_overridden() {
    assert_eq!(filtered(&["clean"]), (argv(&["clean"]), vec![]));
    assert_eq!(
        filtered(&["clean", "test", "-quiet"]),
        (argv(&["clean", "test", "-quiet"]), vec![])
    );
}

#[test]
fn the_agents_swift_flags_are_the_last_given_and_ours_are_appended_to_them() {
    let a = filter_agent_args(&argv(&[
        "OTHER_SWIFT_FLAGS=-DA",
        "OTHER_SWIFT_FLAGS=-DB -Onone",
    ]));
    assert_eq!(a.swift_flags.as_deref(), Some("-DB -Onone"));
    assert_eq!(a.overridden, argv(&["OTHER_SWIFT_FLAGS"]));
    assert!(a.kept.is_empty());
    assert_eq!(filter_agent_args(&argv(&["build"])).swift_flags, None);
    let ours = vec![
        ("A".to_string(), "1".to_string()),
        (
            "OTHER_SWIFT_FLAGS".to_string(),
            "$(inherited) -driver-batch-count 8".to_string(),
        ),
    ];
    let merged = merge_swift_flags(&ours, Some("-DB -Onone"));
    assert_eq!(merged[0], ours[0]);
    assert_eq!(
        merged[1],
        (
            "OTHER_SWIFT_FLAGS".to_string(),
            "-DB -Onone -driver-batch-count 8".to_string()
        )
    );
    assert_eq!(merged.len(), 2);
    assert_eq!(merge_swift_flags(&ours, None), ours);
    // Uncached, ours carries no OTHER_SWIFT_FLAGS: the agent's passes as given.
    assert_eq!(
        merge_swift_flags(&ours[..1], Some("-DB")),
        vec![
            ours[0].clone(),
            ("OTHER_SWIFT_FLAGS".to_string(), "-DB".to_string())
        ]
    );
}

/// A default of ours (`env::DEFAULTS`) goes when the agent's own arguments set it, so the agent's value is the only
/// one. Nothing else of ours goes: a setting that is no default stays though the agent set it, and a longer name, a
/// name with no value or another case is another setting to xcodebuild (`debug_information_format=` leaves
/// `DEBUG_INFORMATION_FORMAT` as it was), so ours stays.
#[test]
fn ours_yield_only_the_defaults_the_agent_set_itself() {
    let ours: Vec<(String, String)> = [("ARCHS", "arm64"), ("DEBUG_INFORMATION_FORMAT", "dwarf")]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
    let yielded = |agent: &[&str]| yield_defaults(ours.clone(), &filter_agent_args(&argv(agent)));
    assert_eq!(
        yielded(&[
            "build",
            "ARCHS=x86_64",
            "DEBUG_INFORMATION_FORMAT=dwarf-with-dsym"
        ]),
        ours[..1]
    );
    for other in [
        "DEBUG_INFORMATION_FORMAT_X=1",
        "DEBUG_INFORMATION_FORMAT",
        "debug_information_format=dwarf-with-dsym",
    ] {
        assert_eq!(yielded(&[other, "ARCHS=x86_64"]), ours, "{other}");
    }
}

/// `env::ALWAYS`'s settings are the build's either way: the agent's is removed and named, never passed only to be
/// beaten by ours, unnamed.
#[test]
fn each_setting_the_build_sets_either_way_is_removed_and_named() {
    for (key, _) in super::ALWAYS {
        let own = format!("{key}=agent");
        let (kept, over) = filtered(&["build", &own, "-quiet"]);
        assert_eq!(kept, argv(&["build", "-quiet"]), "{key}");
        assert_eq!(over, [key], "{key}");
    }
    let keys: Vec<&str> = super::ALWAYS.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        keys,
        [
            "ONLY_ACTIVE_ARCH",
            "ARCHS",
            "COMPILER_INDEX_STORE_ENABLE",
            "CODE_SIGN_IDENTITY"
        ]
    );
}

/// `-xcconfig <file>` leaves the arguments for `read_xcconfig`, the last given winning; it is named only for what the
/// build takes out of it. A trailing `-xcconfig` with no file leaves too, and `read_xcconfig` refuses it: passed on,
/// xcodebuild would read our first setting, `COMPILATION_CACHE_ENABLE_CACHING=YES`, as the file's name.
#[test]
fn the_agents_xcconfig_leaves_the_arguments_and_is_not_named_by_itself() {
    let a = filter_agent_args(&argv(&[
        "-xcconfig",
        "a.xcconfig",
        "build",
        "-xcconfig",
        "b.xcconfig",
    ]));
    assert_eq!(a.kept, argv(&["build"]));
    assert_eq!(a.xcconfig, argv(&["a.xcconfig", "b.xcconfig"]));
    assert!(a.overridden.is_empty(), "{:?}", a.overridden);
    // Two are refused, as xcodebuild refuses them (exit 64).
    let (_, r) = read(
        std::path::Path::new("."),
        &["-xcconfig", "a", "-xcconfig", "b"],
    );
    let why = r.unwrap_err();
    assert!(
        why.contains("option '-xcconfig' may only be provided once"),
        "{why}"
    );
    let a = filter_agent_args(&argv(&["build", "-xcconfig"]));
    assert_eq!(
        (a.kept, a.xcconfig),
        (argv(&["build"]), vec![String::new()])
    );
    let (_, r) = read(std::path::Path::new("."), &["build", "-xcconfig"]);
    assert!(r.unwrap_err().starts_with("-xcconfig names no file"));
}

fn read(dir: &std::path::Path, args: &[&str]) -> (AgentArgs, Result<Vec<String>, String>) {
    let mut a = filter_agent_args(&argv(args));
    let r = a.read_xcconfig(dir, std::path::Path::new("/Dev"), crate::tests::uid());
    (a, r)
}

/// An xcconfig without a setting the build owns is kept whole, in order, and names nothing; a default it sets
/// (`DEBUG_INFORMATION_FORMAT`) for every build is the agent's, so ours yields, as for one given alone, while one under
/// a condition leaves ours for the builds it does not match.
#[test]
fn an_xcconfig_without_owned_settings_is_kept_whole() {
    let d = crate::tests::scratch("args-xcc-plain");
    let text = "OTHER_CFLAGS = $(inherited) -DX\nDEBUG_INFORMATION_FORMAT[config=Debug] = dwarf-with-dsym\n\
                COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS = YES\n";
    std::fs::write(d.join("a.xcconfig"), text).unwrap();
    let (a, r) = read(&d, &["build", "-xcconfig", "a.xcconfig"]);
    assert_eq!(r, Ok(vec![]));
    assert!(a.overridden.is_empty(), "{:?}", a.overridden);
    let names: Vec<&str> = a.from_xcconfig.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "OTHER_CFLAGS",
            "DEBUG_INFORMATION_FORMAT",
            "COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS"
        ]
    );
    let ours = vec![("DEBUG_INFORMATION_FORMAT".to_string(), "dwarf".to_string())];
    assert_eq!(yield_defaults(ours.clone(), &a), ours, "a conditional one");
    for (text, yields) in [
        ("DEBUG_INFORMATION_FORMAT = dwarf-with-dsym\n", true),
        ("FOO = 1\n", false),
    ] {
        std::fs::write(d.join("b.xcconfig"), text).unwrap();
        let (b, _) = read(&d, &["-xcconfig", "b.xcconfig"]);
        assert_eq!(
            yield_defaults(ours.clone(), &b).is_empty(),
            yields,
            "{text}"
        );
    }
    let text = a.xcconfig_text(&[]).unwrap();
    assert!(
        text.contains("\nDEBUG_INFORMATION_FORMAT[config=Debug] = dwarf-with-dsym;\n"),
        "{text}"
    );
}

/// Every setting the build owns comes out of the xcconfig and of what it includes, whatever its condition, named once
/// beside those given alone; `OTHER_SWIFT_FLAGS` stays, named, and gets our tail only when ours carries one.
#[test]
fn an_xcconfig_loses_each_owned_setting_and_names_it() {
    let d = crate::tests::scratch("args-xcc-owned");
    let owned = [
        "COMPILATION_CACHE_ENABLE_CACHING[sdk=iphonesimulator*] = NO",
        "COMPILATION_CACHE_CAS_PATH = /elsewhere",
        "COMPILATION_CACHE_A_FUTURE_ONE = 1",
        "SWIFT_ENABLE_PREFIX_MAPPING = NO",
        "CLANG_ENABLE_PREFIX_MAPPING = NO",
        "SWIFT_ENABLE_PROJECT_PREFIX_MAPPING = NO",
        "CLANG_ENABLE_PROJECT_PREFIX_MAPPING = NO",
        "SWIFT_OTHER_PREFIX_MAPPINGS = /a=/b",
        "CLANG_OTHER_PREFIX_MAPPINGS = /a=/b",
        "CLANG_ENABLE_COMPILE_CACHE = NO",
        "SWIFT_ENABLE_COMPILE_CACHE = NO",
        "ONLY_ACTIVE_ARCH = NO",
        "ARCHS[sdk=iphonesimulator*] = x86_64",
        "COMPILER_INDEX_STORE_ENABLE = YES",
        "CODE_SIGN_IDENTITY = Apple Development",
    ];
    std::fs::write(
        d.join("top.xcconfig"),
        format!(
            "FOO = bar\n#include \"inc.xcconfig\"\nOTHER_SWIFT_FLAGS = $(inherited) -DX\n{}\n",
            owned[1..].join("\n")
        ),
    )
    .unwrap();
    std::fs::write(
        d.join("inc.xcconfig"),
        format!("{}\nARCHS = arm64e\n", owned[0]),
    )
    .unwrap();
    let (a, r) = read(&d, &["ARCHS=x86_64", "-xcconfig", "top.xcconfig"]);
    assert_eq!(r, Ok(vec![]));
    let mut want: Vec<&str> = vec![
        "ARCHS",
        "COMPILATION_CACHE_ENABLE_CACHING",
        "OTHER_SWIFT_FLAGS",
    ];
    want.extend(
        owned[1..]
            .iter()
            .filter_map(|l| l.split([' ', '[']).next())
            .filter(|k| *k != "ARCHS"),
    );
    assert_eq!(a.overridden, want);
    let names: Vec<&str> = a.from_xcconfig.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["FOO", "OTHER_SWIFT_FLAGS"]);
    let ours = [(
        "OTHER_SWIFT_FLAGS".to_string(),
        "$(inherited) -driver-batch-count 8".to_string(),
    )];
    let cached = a.xcconfig_text(&ours).unwrap();
    assert!(
        cached.ends_with(
            "\nFOO = bar;\nOTHER_SWIFT_FLAGS = $(inherited) -DX -driver-batch-count 8;\n"
        ),
        "{cached}"
    );
    let uncached = a.xcconfig_text(&[]).unwrap();
    assert!(
        uncached.ends_with("\nOTHER_SWIFT_FLAGS = $(inherited) -DX;\n"),
        "{uncached}"
    );
    for (key, _) in super::ALWAYS {
        assert!(!cached.contains(key), "{key}: {cached}");
    }
    assert!(
        !cached.contains("COMPILATION_CACHE") && !cached.contains("PREFIX_MAPPING"),
        "{cached}"
    );
}

/// Nothing kept, nothing passed; no `-xcconfig`, nothing read.
#[test]
fn an_xcconfig_of_owned_settings_only_or_none_passes_no_file() {
    let d = crate::tests::scratch("args-xcc-none");
    std::fs::write(d.join("o.xcconfig"), "ARCHS = x86_64\n").unwrap();
    let (a, r) = read(&d, &["-xcconfig", "o.xcconfig"]);
    assert_eq!((r, a.overridden.clone()), (Ok(vec![]), argv(&["ARCHS"])));
    assert_eq!(a.xcconfig_text(&[]), None);
    let (a, r) = read(&d, &["build"]);
    assert_eq!((r, a.xcconfig_text(&[])), (Ok(vec![]), None));
}

/// A file read otherwise than Xcode reads it refuses the build with the rule's name and the file's error; an absolute
/// `-xcconfig` is read where it is, a relative one from where xcodebuild runs.
#[test]
fn an_xcconfig_that_cannot_be_read_as_xcode_reads_it_refuses_the_build() {
    let d = crate::tests::scratch("args-xcc-refused");
    std::fs::write(d.join("bad.xcconfig"), "A = 1\nthis is bad\n").unwrap();
    let abs = d.join("bad.xcconfig").display().to_string();
    for given in ["bad.xcconfig", abs.as_str()] {
        let (_, r) = read(&d, &["-xcconfig", given]);
        let e = r.unwrap_err();
        assert!(
            e.starts_with(&format!("-xcconfig {given} refused: ")),
            "{e}"
        );
        assert!(
            e.contains("bad.xcconfig line 2: expected a ‘=’, but found i"),
            "{e}"
        );
    }
    let (_, r) = read(&d.join("elsewhere"), &["-xcconfig", "bad.xcconfig"]);
    assert!(r.unwrap_err().contains("cannot be read"));
}
