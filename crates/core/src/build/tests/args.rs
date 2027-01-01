//! The agent's arguments on the fake xcodebuild's command line: an option's value stays beside it, and a trailing
//! option that is not one of xcodebuild's flags refuses the build before xcodebuild runs.

use super::*;

/// The call line `run` gives the fake for `args`: the actions, the container and ours, then `rest`, then the settings.
fn call_line(r: &Rig, env: &Env, actions: &[&str], rest: &[&str]) -> String {
    let project = format!("{}/src/Sample/Sample.xcodeproj", r.root.display());
    let mut want: Vec<String> = actions.iter().map(|s| s.to_string()).collect();
    for a in [
        "-project",
        &project,
        "-scheme",
        "Sample",
        "-configuration",
        "Debug",
        "-destination",
        "generic/platform=iOS Simulator",
    ] {
        want.push(a.to_string());
    }
    want.extend(env.args.iter().cloned());
    want.extend(rest.iter().map(|s| s.to_string()));
    want.extend(env.settings.iter().map(|(k, v)| format!("{k}={v}")));
    want.join(" ")
}

#[tokio::test]
async fn an_options_value_spelled_like_an_action_stays_beside_its_option() {
    let r = Rig::new("testplan").await;
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    let res = r.run(&env, &["test", "-testPlan", "test"]).await;
    assert!(res.ok, "{}", fs::read_to_string(&res.log).unwrap());
    let want = call_line(&r, &env, &["test"], &["-testPlan", "test"]);
    assert_eq!(r.calls(&env), [want]);
}

/// The agent's arguments ending in an option that is not one of xcodebuild's flags refuse the build before xcodebuild
/// runs: passed on, xcodebuild may take what follows, `COMPILATION_CACHE_ENABLE_CACHING=YES` when cached, as its
/// value. An option that takes a value, a user default and an option no Xcode we read has: nothing is spawned, cached
/// or not; the result is `off (args_refused)`, the log's one line names the option, and what the build took out is
/// still named.
#[tokio::test]
async fn a_trailing_option_that_is_not_a_flag_refuses_the_build_before_xcodebuild_runs() {
    let r = Rig::new("trailing").await;
    for last in [
        "-resultBundlePath",
        "-IDEBuildOperationMaxNumberOfConcurrentCompileTasks",
        "-aNewXcodesOption",
    ] {
        for cached in [true, false] {
            let env = r.env(cached);
            r.plan(&env, &["0 now done"]);
            let res = r
                .run(&env, &["build", last, "-derivedDataPath", "/x"])
                .await;
            assert!(!res.ok);
            assert_eq!(r.calls(&env), Vec::<String>::new(), "xcodebuild ran");
            assert_eq!(res.cache.status.label(), "off (args_refused)");
            assert_eq!(res.overridden, ["-derivedDataPath"]);
            let log = fs::read_to_string(&res.log).unwrap();
            let want = format!("draftvm: {last} ends your arguments, actions aside");
            assert!(log.starts_with(&want), "{log}");
            assert_eq!(log.lines().count(), 1, "{log}");
            // What a script can leave at the log's name: the next refusal is still said.
            fs::remove_file(&res.log).unwrap();
            fs::create_dir(&res.log).unwrap();
        }
    }
    let env = r.env(true);
    r.plan(&env, &["0 now done"]);
    let res = r
        .run(
            &env,
            &[
                "build",
                "-IDEBuildOperationMaxNumberOfConcurrentCompileTasks=4",
                "-quiet",
            ],
        )
        .await;
    assert!(res.ok, "a default given its value and a flag build");
}
