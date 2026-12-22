//! A compiler's crash in a cached build: what counts as one, read from the crash handler's structure as xcodebuild
//! prints it, and the one uncached rerun it gets, `off (compiler_crashed)`.

use super::*;

/// A swift-frontend crash as xcodebuild 26.6 prints it, its paths and pod made up: the compiler's message glued to
/// the handler's banner on one line, then LLVM's `Stack dump:` and its numbered frames on stdout (`note:` lines of
/// another task can land among them), `** BUILD FAILED **` and the failed commands on stderr.
const SWIFT_CRASH: &str = concat!(
    "Cache miss\\nbad_optional_access was thrown in -fno-exceptions modePlease submit a bug report ",
    "(https://swift.org/contributing/#reporting-bugs) and include the crash backtrace.\\nStack dump:\\n",
    "0.\tProgram arguments: /Applications/Xcode-26.6.0.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/",
    "usr/bin/swift-frontend -frontend -c /w/Pods/Widgets/A.swift -primary-file /w/Pods/Widgets/B.swift\\n",
    "note: Crash reproducer created in /w/dd/crash (in target 'Widgets' from project 'Pods')\\n",
    "1.\tApple Swift version 6.3.3 (swiftlang-6.3.3.1.3 clang-2100.1.1.101)\\n",
    "2.\tCompiling with effective version 5.10",
    "|2>|** BUILD FAILED **\\n\\nThe following build commands failed:\\n",
    "\tSwiftCompile normal arm64 /w/Pods/Widgets/B.swift (in target 'Widgets' from project 'Pods')\\n(1 failure)",
);
/// Apple clang's crash, its banner at a line's start (the strings of Xcode 26.6's `clang`).
const CLANG_CRASH: &str = concat!(
    "PLEASE submit a bug report to http://developer.apple.com/bugreporter/ and include the crash backtrace, ",
    "preprocessed source, and associated run script.\\nStack dump:\\n",
    "0.\tProgram arguments: /Dev/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang -x objective-c -c /w/W.m\\n",
    "1.\t<eof> parser at end of file\\n",
    "clang: error: clang frontend command failed with exit code 139 (use -v to see invocation)",
    "|2>|** BUILD FAILED **",
);
/// The banner glued to another task's line, and another line between the stack dump and its program.
const GLUED_CRASH: &str = concat!(
    "SwiftCompile normal arm64 /w/B.swiftPlease submit a bug report ",
    "(https://swift.org/contributing/#reporting-bugs) and include the crash backtrace.\\nStack dump:\\n",
    "note: Crash reproducer created in /w/dd/crash (in target 'App' from project 'App')\\n",
    "0.  Program arguments: /Applications/Xcode 26.app/usr/bin/swift-frontend -frontend -c /w/B.swift",
);
/// No banner at all: the stack dump and a versioned clang's program are the evidence.
const BARE_CRASH: &str =
    "Stack dump:\\n0.\tProgram arguments: /usr/bin/clang-21 -cc1 -triple arm64";

/// A compiler that crashes in a cached build is a caching failure: the build runs once more without the cache, says
/// so in its log, and its result is the rerun's, `off (compiler_crashed)`. The evidence is the crash handler's
/// structure, wherever its banner is.
#[tokio::test]
async fn a_compiler_crash_in_a_cached_build_rebuilds_once_without_the_cache() {
    let r = Rig::new("rerun-crash").await;
    let env = r.env(true);
    for crash in [SWIFT_CRASH, CLANG_CRASH, GLUED_CRASH, BARE_CRASH] {
        // The last kind's crash is remembered (`crash_memory.rs`): deleted, as an agent's retry does.
        let memory = format!("draftvm-crashed-{XCODE_BUILD}.json");
        let _ = fs::remove_file(env.derived_data.with_file_name(memory));
        r.plan(&env, &[&format!("65 now {crash}"), "0 now uncached ok"]);
        let res = r.run(&env, &[]).await;
        assert!(res.ok, "{crash}");
        assert_eq!(
            res.cache.status,
            Status::Off {
                reason: Reason::CompilerCrashed
            },
            "{crash}"
        );
        let calls = r.calls(&env);
        assert_eq!(calls.len(), 2, "{crash}");
        assert!(
            calls[1].contains("COMPILATION_CACHE_ENABLE_CACHING=NO"),
            "{}",
            calls[1]
        );
        let log = fs::read_to_string(&res.log).unwrap();
        assert!(
            log.contains("draftvm: rebuilding without the cache: compiler_crashed"),
            "{log}"
        );
    }
}

/// A compiler that crashes without the cache too: one rerun, then the build's own failure, never a loop.
#[tokio::test]
async fn a_compiler_that_crashes_uncached_too_fails_after_one_rerun() {
    let r = Rig::new("rerun-crash-always").await;
    let env = r.env(true);
    r.plan(
        &env,
        &[
            &format!("65 now {SWIFT_CRASH}"),
            &format!("65 now {SWIFT_CRASH}"),
        ],
    );
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(
        res.cache.status,
        Status::Off {
            reason: Reason::CompilerCrashed
        }
    );
    assert_eq!(r.calls(&env).len(), 2);
}

/// Words of a crash are no crash: a line that is exactly `Stack dump:` must be followed, within a few lines, by LLVM's
/// `0.  Program arguments:` naming a compiler. "bug report" in a diagnostic, a stack dump with no program, `Stack
/// dump:` inside other text, the program too far below, or a crash of the linker or of a script: no rerun.
#[tokio::test]
async fn words_of_a_crash_in_a_diagnostic_are_no_crash_and_rerun_nothing() {
    let r = Rig::new("rerun-crash-words").await;
    let env = r.env(true);
    for text in [
        "/w/A.swift:3:1: error: Please submit a bug report (https://swift.org/contributing/#reporting-bugs)\\nStack dump:",
        "/w/A.swift:3:1: error: fatal error encountered during compilation; please submit a bug report",
        "Stack dump:\\n0.\tProgram arguments: a script",
        "Cache miss\\nStack dump:\\n1.\tApple Swift version 6.3.3 (swiftlang-6.3.3.1.3 clang-2100.1.1.101)",
        "/w/A.swift:3:1: error: \"Stack dump:\" expected\\n0.\tProgram arguments: /usr/bin/clang -c /w/a.c",
        "Stack dump:\\na\\nb\\nc\\nd\\ne\\n0.\tProgram arguments: /usr/bin/swift-frontend -frontend -c /w/A.swift",
        "Stack dump:\\n0.\tProgram arguments: /bin/sh -c /usr/bin/swift-frontend -frontend",
        "Stack dump:\\n0.\tProgram arguments: /usr/bin/clang-format -i /w/a.c",
        concat!(
            "PLEASE submit a bug report to http://developer.apple.com/bugreporter/ and include the crash backtrace.",
            "\\nStack dump:\\n0.\tProgram arguments: /Dev/Toolchains/XcodeDefault.xctoolchain/usr/bin/ld -arch arm64 ",
            "-o /w/dd/App.app/App\\nclang: error: linker command failed with exit code 1",
            "|2>|** BUILD FAILED **",
        ),
    ] {
        r.plan(&env, &[&format!("65 now {text}"), "0 now never"]);
        let res = r.run(&env, &[]).await;
        assert!(!res.ok, "{text}");
        assert_eq!(r.calls(&env).len(), 1, "{text}");
        assert_ne!(
            res.cache.status,
            Status::Off {
                reason: Reason::CompilerCrashed
            },
            "{text}"
        );
    }
}

/// The crashed program is looked for in the four lines after `Stack dump:`, from the next line on, and no further.
#[test]
fn the_crashed_program_is_read_within_four_lines_after_the_stack_dump() {
    let report = |between: usize| {
        let notes = "note: another task's line\n".repeat(between);
        format!("a line before\nStack dump:\n{notes}0.\tProgram arguments: /usr/bin/clang -cc1")
    };
    assert!(crate::build::compiler_crashed(&report(3)));
    assert!(!crate::build::compiler_crashed(&report(4)));
}
