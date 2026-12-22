//! xcodebuild's options and flags (`options.rs`), pinned, and the argument after an option that takes a value read as
//! its value; what `check` refuses of them is `tests_trailing.rs`'s.

use super::*;

/// Every option `xcodebuild -help` shows taking a value on Xcode 27.2 (27B52), its output captured to a file, and the
/// last 8, named by `Xcode3Core`'s strings alone and seen to take `FOO=1` as their value. Written out here, never read from the table, so the test can disagree
/// with it.
pub(super) const HELP_27B52: [&str; 91] = [
    "-project",
    "-target",
    "-workspace",
    "-scheme",
    "-configuration",
    "-xcconfig",
    "-arch",
    "-sdk",
    "-toolchain",
    "-destination",
    "-destination-timeout",
    "-jobs",
    "-maximum-concurrent-test-device-destinations",
    "-maximum-concurrent-test-simulator-destinations",
    "-parallel-testing-enabled",
    "-parallel-testing-worker-count",
    "-maximum-parallel-testing-workers",
    "-convert-project",
    "-find-executable",
    "-find-library",
    "-enableAddressSanitizer",
    "-enableThreadSanitizer",
    "-enableUndefinedBehaviorSanitizer",
    "-resultBundlePath",
    "-resultStreamPath",
    "-resultBundleVersion",
    "-clonedSourcePackagesDirPath",
    "-derivedDataPath",
    "-archivePath",
    "-exportOptionsPlist",
    "-enableCodeCoverage",
    "-enableCodesizeProfile",
    "-codesizeProfileOutputDir",
    "-exportPath",
    "-enablePerformanceTestsDiagnostics",
    "-test-timeouts-enabled",
    "-default-test-execution-time-allowance",
    "-maximum-test-execution-time-allowance",
    "-test-iterations",
    "-test-repetition-relaunch-enabled",
    "-collect-test-diagnostics",
    "-packageAuthorizationProvider",
    "-platform",
    "-osVersion",
    "-modelCode",
    "-architecture",
    "-importPath",
    "-downloadPlatform",
    "-importPlatform",
    "-downloadComponent",
    "-importComponent",
    "-deleteComponent",
    "-showComponent",
    "-localizationPath",
    "-exportLanguage",
    "-defaultLanguage",
    "-xctestrun",
    "-testProductsPath",
    "-testPlan",
    "-only-testing",
    "-skip-testing",
    "-only-test-configuration",
    "-skip-test-configuration",
    "-testLanguage",
    "-testRegion",
    "-test-enumeration-style",
    "-test-enumeration-format",
    "-test-enumeration-output-path",
    "-packageCachePath",
    "-defaultPackageRegistryURL",
    "-packageDependencySCMToRegistryTransformation",
    "-packageFingerprintPolicy",
    "-packageSigningEntityPolicy",
    "-authenticationKeyPath",
    "-authenticationKeyID",
    "-authenticationKeyIssuerID",
    "-scmProvider",
    "-buildVersion",
    "-architectureVariant",
    "-framework",
    "-library",
    "-headers",
    "-output",
    "-only-testing-tags",
    "-skip-testing-tags",
    "-config",
    "-trace-collection-enabled",
    "-action",
    "-enableLocalizableStringsData",
    "-performance-test-configuration",
    "-testApplicationMapping",
];

/// Every flag Xcode 27.2 (27B52) names: the help's 40 in "Options:", three more in its usage lines and text, the man
/// page's two test flags the help lacks, and 10 named by `Xcode3Core`'s strings alone and seen to leave `FOO=1` a
/// setting. Written out here, never read from the table.
pub(super) const FLAGS_27B52: [&str; 55] = [
    "-usage",
    "-help",
    "-verbose",
    "-license",
    "-checkFirstLaunchStatus",
    "-runFirstLaunch",
    "-alltargets",
    "-parallelizeTargets",
    "-quiet",
    "-hideShellScriptEnvironment",
    "-showsdks",
    "-showdestinations",
    "-showTestPlans",
    "-showBuildSettings",
    "-showBuildSettingsForIndex",
    "-list",
    "-version",
    "-exportArchive",
    "-exportNotarizedApp",
    "-skipUnavailableActions",
    "-exportLocalizations",
    "-importLocalizations",
    "-retry-tests-on-failure",
    "-run-tests-until-failure",
    "-enumerate-tests",
    "-resolvePackageDependencies",
    "-disableAutomaticPackageResolution",
    "-onlyUsePackageVersionsFromResolvedFile",
    "-skipPackageUpdates",
    "-disablePackageRepositoryCache",
    "-skipPackagePluginValidation",
    "-skipMacroValidation",
    "-skipPackageSignatureValidation",
    "-json",
    "-allowProvisioningUpdates",
    "-allowProvisioningDeviceRegistration",
    "-showBuildTimingSummary",
    "-create-xcframework",
    "-downloadAllPlatforms",
    "-prepareDeviceSupport",
    "-includeScreenshots",
    "-mergeImport",
    "-checkForNewerComponents",
    "-disable-concurrent-destination-testing",
    "-parallelize-tests-among-destinations",
    "-skipUnsupportedDestinations",
    "-usePackageSupportBuiltinSCM",
    "-disable-concurrent-testing",
    "-run-skipped-tests-only",
    "-include-xctest-tests",
    "-skip-installing-test-products",
    "-enable-testing-mte",
    "-scm-disable-keychain",
    "-only-testing-shared-tests",
    "-teamID",
];

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn check(args: &[&str]) -> (AgentArgs, Result<Vec<String>, (Reason, String)>) {
    let mut a = filter_agent_args(&argv(args));
    let r = a.check(Path::new("."), Path::new("/Dev"), crate::tests::uid());
    (a, r)
}

/// The build's own options and `-xcconfig` stay the build's wherever they stand, since xcodebuild reads a known
/// option after `-sdk` as an option.
#[test]
fn an_options_value_is_never_read_as_an_action_or_a_setting() {
    let a = filter_agent_args(&argv(&["test", "-testPlan", "test", "-sdk", "build"]));
    assert_eq!(a.actions().collect::<Vec<_>>(), ["test"]);
    assert_eq!(
        a.rest().collect::<Vec<_>>(),
        ["-testPlan", "test", "-sdk", "build"]
    );
    assert_eq!(check(&["test", "-testPlan", "test"]).1, Ok(vec![]));
    // So for the options only the binary names: `-only-testing-tags build` keeps its tag, `-config ARCHS=x86_64` its name.
    let a = filter_agent_args(&argv(&[
        "build",
        "-only-testing-tags",
        "build",
        "-config",
        "ARCHS=x86_64",
    ]));
    assert_eq!(a.actions().collect::<Vec<_>>(), ["build"]);
    assert_eq!(a.overridden, Vec::<String>::new());
    // The filter's reading of a value spelled like an option that takes one: a value, so `build` is an action.
    // xcodebuild reads `-sdk` there as an option and refuses the list ("-only-testing requires a valid, non-empty test
    // identifier"); either way nothing of the build's is taken.
    let a = filter_agent_args(&argv(&["-only-testing", "-sdk", "build"]));
    assert_eq!(a.actions().collect::<Vec<_>>(), ["build"]);
    let a = filter_agent_args(&argv(&[
        "-only-testing",
        "ARCHS=x86_64",
        "-testPlan",
        "OTHER_SWIFT_FLAGS=-DA",
        "-skip-testing",
        "DEBUG_INFORMATION_FORMAT=dwarf-with-dsym",
        "ONLY_ACTIVE_ARCH=NO",
    ]));
    assert_eq!(
        a.rest().collect::<Vec<_>>(),
        [
            "-only-testing",
            "ARCHS=x86_64",
            "-testPlan",
            "OTHER_SWIFT_FLAGS=-DA",
            "-skip-testing",
            "DEBUG_INFORMATION_FORMAT=dwarf-with-dsym"
        ]
    );
    assert_eq!(
        (a.overridden.as_slice(), a.swift_flags.as_deref()),
        (&["ONLY_ACTIVE_ARCH".to_string()][..], None)
    );
    let ours = vec![("DEBUG_INFORMATION_FORMAT".to_string(), "dwarf".to_string())];
    assert_eq!(
        yield_defaults(ours.clone(), &a),
        ours,
        "a value is no setting of the agent's"
    );
    let a = filter_agent_args(&argv(&[
        "-sdk",
        "-derivedDataPath",
        "/x",
        "-quiet",
        "-xcconfig",
        "a.xcconfig",
    ]));
    assert_eq!(a.rest().collect::<Vec<_>>(), ["-sdk", "-quiet"]);
    assert_eq!(
        (a.overridden, a.xcconfig),
        (
            vec!["-derivedDataPath".to_string()],
            vec!["a.xcconfig".to_string()]
        )
    );
}

#[test]
fn the_options_that_take_a_value_are_those_xcodebuild_27b52_lists() {
    let mut want = HELP_27B52.to_vec();
    let mut got = VALUE_OPTIONS.to_vec();
    want.sort_unstable();
    got.sort_unstable();
    assert_eq!(got, want);
}

#[test]
fn the_flags_are_those_xcodebuild_27b52_names() {
    let mut want = FLAGS_27B52.to_vec();
    let mut got = FLAGS.to_vec();
    want.sort_unstable();
    got.sort_unstable();
    assert_eq!(got, want);
}
