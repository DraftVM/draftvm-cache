//! Which file a failed cached build's diagnostics name, so that it runs once more for it (`changed::during`): only a
//! compiler's error, or a note that belongs to one, naming a file changed while the build ran that the build did not
//! write itself. A warning's note, and a copy the build made in a `Build/` folder or its kept tree, are the build's own
//! failure: one run, reported as it is, as an uncached build reports it (the a1-left check builds of 2026-11-19).

use super::changed::header;
use super::*;
use crate::apppack::testrepo::build_db;

/// The bare React Native app's first cached build on Xcode 26.6, its log cut where it names files: a warning's note on
/// a React Native header the build copied into the kept tree's products (where `main` took the file from), then the
/// emitted-module-interface verification of a pod failing on two headers not found, every error in a copy in the kept
/// tree's `Build/`. Paths as `@KEPT@` and `@CO@`.
const RN_26: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/build/rn-26.6-verify-failed.txt"
);

/// A plan line printing `text` as the fake's log: its lines joined, its backslashes kept (the fake prints with `%b`).
fn printing(code: u8, text: &str) -> String {
    format!(
        "{code} now {}",
        text.replace('\\', "\\\\").replace('\n', "\\n")
    )
}

/// The app's own failure is the build's, at once: an uncached build of that tree fails the same way the first time and
/// passes the second, and the cached build that ran once more passed by skipping the verification (series 1b). Every
/// file a line of the excerpt names is made, dated after the build's start, as the build's copies are.
#[tokio::test]
async fn the_bare_react_native_apps_own_failure_on_xcode_26_6_runs_once() {
    let r = Rig::new("diag-rn-26").await;
    let env = r.env(true);
    let text = fs::read_to_string(RN_26)
        .unwrap()
        .replace("@KEPT@", &env.derived_data.display().to_string())
        .replace("@CO@", &r.root.join("co").display().to_string());
    // The database names them too, so the failed build's question finds them changed and leaves them out as the
    // build's own.
    let mut read = Vec::new();
    for line in text.lines().filter(|l| l.starts_with('/')) {
        let (path, _) = line.split_once(':').unwrap();
        read.push(format!("N{}", header(Path::new(path), true).display()));
    }
    read.sort();
    read.dedup();
    build_db(&env.derived_data, &read);
    r.plan(&env, &[&printing(65, &text), "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(res.retried, None);
    assert_eq!(r.calls(&env).len(), 1);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(!log.contains("changed while"), "{log}");
    assert!(
        log.contains("error: 'BorrowingReference.hpp' file not found"),
        "{log}"
    );
}

/// A warning's note naming a file saved while the build ran, in a build that failed on an error in a file older than
/// it: clang's deprecation note under a warning is no part of the error, so one run.
#[tokio::test]
async fn a_warnings_note_naming_a_changed_file_runs_once() {
    let r = Rig::new("diag-warning-note").await;
    let env = r.env(true);
    let user = header(&r.root.join("src/Sample/User.m"), false);
    let saved = header(&r.root.join("src/Sample/Saved.h"), true);
    let (u, s) = (user.display(), saved.display());
    let failed = format!(
        "{u}:3:9: warning: 'old' is deprecated [-Wdeprecated-declarations]\n{s}:1:6: note: 'old' has been explicitly \
         marked deprecated here\n{u}:7:1: error: use of undeclared identifier 'missing'"
    );
    r.plan(&env, &[&printing(65, &failed), "0 now never"]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok);
    assert_eq!(res.retried, None);
    assert_eq!(r.calls(&env).len(), 1);
}

/// A real stale read behind warnings' notes, the shape of a private app's first builds on Xcode 27.2 with made-up
/// names: a warning's note on a header copied into the kept tree's products and another on a header saved during the
/// build come first, then the error in a pod's header that a script phase rewrote during the build. One more run, and
/// `retried` names the pod's header.
#[tokio::test]
async fn a_stale_header_after_warnings_notes_is_the_file_retried() {
    let r = Rig::new("diag-stale-after").await;
    let env = r.env(true);
    let co = r.root.join("co");
    let copy = header(
        &env.derived_data
            .join("Build/Products/Debug-iphonesimulator/ModA/ModA.framework/Headers/Mutation.h"),
        true,
    );
    let saved = header(&co.join("ios/App/Saved.h"), true);
    let user = header(&co.join("node_modules/mod-b/ios/ModB.mm"), false);
    let includer = header(&co.join("node_modules/mod-b/ios/ModB.h"), false);
    let pod = header(&co.join("ios/Pods/PodC/Sources/include/PodC.h"), true);
    let (c, s, u, i, p) = (
        copy.display(),
        saved.display(),
        user.display(),
        includer.display(),
        pod.display(),
    );
    let failed = format!(
        "{c}:46:7: warning: declaration is marked with '@deprecated' command but does not have a deprecation attribute\n\
         {c}:48:3: note: add a deprecation attribute to the declaration to silence this warning\n\
         {u}:20:5: warning: 'old' is deprecated [-Wdeprecated-declarations]\n\
         {s}:2:6: note: 'old' has been explicitly marked deprecated here\n\
         In file included from {u}:16:\nIn file included from {i}:7:\n\
         {p}:19:1: error: unknown type name 'PodPoint'"
    );
    r.plan(&env, &[&printing(65, &failed), "0 now retried ok"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok);
    assert_eq!(r.calls(&env).len(), 2);
    assert_eq!(res.retried.as_ref(), Some(&pod));
    let said = format!("draftvm: {p} changed while this cached build ran");
    assert!(fs::read_to_string(&res.log).unwrap().contains(&said));
}

/// An error in a file the build wrote itself is the build's own, however new the file: a copy in the kept tree's
/// products, an interface Swift emitted in its intermediates, a package the build checked out into it, and a copy in
/// another lane's products (a cache hit's dependencies name the lane that filled it). One run each; the same error in
/// a file of the checkout runs once more, so the folder alone kept them out.
#[tokio::test]
async fn an_error_in_a_file_the_build_wrote_itself_runs_once() {
    let r = Rig::new("diag-own").await;
    let env = r.env(true);
    let kept = fs::canonicalize(&env.derived_data).unwrap();
    let own = [
        kept.join("Build/Products/Debug-iphonesimulator/PodA/PodA.framework/Headers/PodA.h"),
        kept.join("Build/Intermediates.noindex/Pods.build/Debug-iphonesimulator/PodA.build/Objects-normal/arm64/PodA.private.swiftinterface"),
        kept.join("SourcePackages/checkouts/pkg/Sources/Pkg/Pkg.swift"),
        r.root.join("derived/b/other/Build/Products/Debug-iphonesimulator/x.h"),
    ];
    for file in own {
        let file = header(&file, true);
        let failed = format!(
            "{}:6:19: error: could not build module 'PodA'",
            file.display()
        );
        r.plan(&env, &[&printing(65, &failed), "0 now never"]);
        let res = r.run(&env, &[]).await;
        assert!(!res.ok, "{}", file.display());
        assert_eq!(res.retried, None, "{}", file.display());
        assert_eq!(r.calls(&env).len(), 1, "{}", file.display());
    }
    let gen = header(&r.root.join("co/ios/Gen.h"), true);
    let failed = format!(
        "{}:6:19: error: could not build module 'PodA'",
        gen.display()
    );
    r.plan(&env, &[&printing(65, &failed), "0 now retried ok"]);
    assert_eq!(r.run(&env, &[]).await.retried, Some(gen));
}

/// The cases considered, each a log and the file it names, if any. `N` and `O` are a file changed during the build and
/// one older than it; `K` is the kept tree.
#[test]
fn which_line_names_the_file_a_failed_build_runs_once_more_for() {
    use crate::build::changed::during;
    let d = crate::tests::scratch("diag-table");
    let started = std::time::SystemTime::now();
    let kept = d.join("derived/a/app/17F113");
    let n = header(&d.join("co/N.h"), true);
    let o = header(&d.join("co/O.m"), false);
    let (n_, o_) = (n.display().to_string(), o.display().to_string());
    let new = |rel: &str| header(&d.join(rel), true).display().to_string();
    let (products, intermediates, package, other_lane, other_objects, generated) = (
        new("derived/a/app/17F113/Build/Products/Debug-iphonesimulator/P/P.framework/Headers/P.h"),
        new("derived/a/app/17F113/Build/Intermediates.noindex/Pods.build/P.build/Objects-normal/arm64/P.private.swiftinterface"),
        new("derived/a/app/17F113/SourcePackages/checkouts/pkg/Sources/Pkg/Pkg.swift"),
        new("derived/b/app/17F113/Build/Products/Debug-iphonesimulator/x.h"),
        new("derived/b/app/17F113/Build/Intermediates.noindex/P.build/x.swiftinterface"),
        new("co/ios/build/generated/ios/Spec.h"),
    );
    let found = |log: &str| during(log, started, &kept);
    let gen = PathBuf::from(&generated);
    let own = |count: usize| -> String {
        let lines: String = (0..count)
            .map(|i| format!("{}/Build/Products/x{i}.h:1:1: error: e\n", kept.display()))
            .collect();
        format!("{lines}{n_}:3:1: error: x")
    };
    let cases: Vec<(&str, String, Option<&PathBuf>)> = vec![
        ("an error", format!("{n_}:3:1: error: x"), Some(&n)),
        ("a fatal error", format!("{n_}:3:10: fatal error: 'y.h' file not found"), Some(&n)),
        (
            "an error's note naming another file: clang's stale declaration",
            format!("{o_}:2:27: error: too many arguments\n{n_}:1:5: note: 'f' declared here"),
            Some(&n),
        ),
        (
            "a warning's note",
            format!("{o_}:3:9: warning: 'f' is deprecated\n{n_}:1:6: note: 'f' has been explicitly marked deprecated here"),
            None,
        ),
        (
            "a note after an error, then a warning, then the warning's note",
            format!("{o_}:2:1: error: e\n{o_}:4:1: warning: w\n{n_}:1:1: note: n"),
            None,
        ),
        ("a note with no diagnostic before it", format!("{n_}:1:5: note: n"), None),
        (
            "a remark's note, after an error",
            format!("{o_}:2:1: error: e\n{o_}:1:1: remark: compile job cache miss\n{n_}:1:1: note: n"),
            None,
        ),
        (
            "Swift's notes after an error, whichever error they lead to: counted until a warning",
            format!("{o_}:10:10: error: 'B.hpp' file not found\n{n_}:11:10: note: while building module 'M' imported from {n_}:11:"),
            Some(&n),
        ),
        (
            "a note after an error with no file: none, an error with no place names nothing",
            format!("{o_}:4:1: warning: w\nerror: emit-module command failed with exit code 1\n{n_}:1:1: note: n"),
            None,
        ),
        ("clang's include line, no column", format!("In file included from {n_}:3:\n{o_}:1:1: error: e"), None),
        (
            "a linker error",
            "ld: symbol(s) not found for architecture arm64\nclang: error: linker command failed with exit code 1".to_string(),
            None,
        ),
        ("a copy in the kept tree's products", format!("{products}:10:10: error: 'B.hpp' file not found"), None),
        ("Swift's interface in the intermediates", format!("{intermediates}:6:19: error: could not build module 'P'"), None),
        ("a package checked out into the kept tree", format!("{package}:2:1: error: e"), None),
        ("another lane's products", format!("{other_lane}:2:1: error: e"), None),
        ("another lane's intermediates", format!("{other_objects}:2:1: error: e"), None),
        (
            "the first mark in a line counts: a warning whose text holds an error's mark ends the notes",
            format!("{o_}:2:1: error: e\n{o_}:3:1: warning: w: error: z\n{n_}:1:1: note: n"),
            None,
        ),
        ("the first mark in a line counts: an error whose text holds a note's mark", format!("{n_}:3:1: error: x: note: y"), Some(&n)),
        ("64 errors in the build's own files, then the stale one: the cap counts asked files", own(64), Some(&n)),
        ("63 errors in the build's own files, then the stale one", own(63), Some(&n)),
        (
            "codegen's output in the checkout: a script phase rewriting it is the stale read's own shape",
            format!("{generated}:2:1: error: e"),
            Some(&gen),
        ),
    ];
    let wrong: Vec<String> = cases
        .into_iter()
        .filter_map(|(case, log, want)| {
            let got = found(&log);
            (got.as_ref() != want).then(|| format!("{case}: {got:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
