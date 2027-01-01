//! No dSYM in a Debug build unless the agent asks for one: the `DEBUG_INFORMATION_FORMAT` xcodebuild gets, cached and
//! with `--cache off`, and the line an archive gets.

use super::*;

const SETTING: &str = "DEBUG_INFORMATION_FORMAT=";

/// One build as the agent sees it.
struct Seen {
    /// The `DEBUG_INFORMATION_FORMAT` arguments xcodebuild got.
    given: Vec<String>,
    overridden: Vec<String>,
    /// The log's `draftvm:` lines.
    notes: Vec<String>,
}

/// For the agent's `args`, a cached build and then a `--cache off` one.
async fn builds(r: &Rig, args: &[&str]) -> Vec<Seen> {
    builds_of(r, "Debug", args).await
}

async fn builds_of(r: &Rig, configuration: &str, args: &[&str]) -> Vec<Seen> {
    let off = r.cache.prepare("app", CacheWanted::Off).await.unwrap();
    let mut out = Vec::new();
    for (env, cache) in [(r.env(true), CacheWanted::On), (off, CacheWanted::Off)] {
        r.plan(&env, &["0 now done"]);
        let req = BuildRequest {
            cache,
            configuration: configuration.into(),
            ..r.request(args)
        };
        let res = run(Path::new(FAKE), &req, &env, &r.cache, false)
            .await
            .unwrap();
        assert!(res.ok, "{cache:?}");
        let call = r.calls(&env).remove(0);
        let lines = |text: &str, prefix: &str| -> Vec<String> {
            text.split([' ', '\n'])
                .filter(|a| a.starts_with(prefix))
                .map(String::from)
                .collect()
        };
        let log = fs::read_to_string(&res.log).unwrap();
        out.push(Seen {
            given: lines(&call, SETTING),
            overridden: res.overridden,
            notes: log
                .lines()
                .filter(|l| l.starts_with("draftvm:"))
                .map(String::from)
                .collect(),
        });
    }
    out
}

/// The dSYM step costs every build that relinks, and the debugger reads the objects' DWARF without one: the build
/// skips it, cached or not.
#[tokio::test]
async fn a_build_skips_the_dsym_cached_or_not() {
    let r = Rig::new("dsym").await;
    for seen in builds(&r, &["build"]).await {
        assert_eq!(seen.given, ["DEBUG_INFORMATION_FORMAT=dwarf"]);
        assert!(seen.overridden.is_empty(), "{:?}", seen.overridden);
    }
}

/// Outside Debug the project decides: a Release script that sends the dSYM to a crash reporter fails without one,
/// and an archive then says nothing.
#[tokio::test]
async fn only_a_debug_configuration_goes_without_a_dsym() {
    let r = Rig::new("dsym-release").await;
    for (configuration, skips) in [
        ("Release", false),
        ("Production", false),
        ("Debug Staging", true),
        ("debug", true),
    ] {
        for seen in builds_of(&r, configuration, &["archive"]).await {
            assert_eq!(seen.given.len(), usize::from(skips), "{configuration}");
            assert_eq!(seen.notes.len(), usize::from(skips), "{configuration}");
        }
    }
}

/// An agent that wants a dSYM sets the setting itself: its value, `dwarf-with-dsym` or even `dwarf`, is the only one
/// xcodebuild gets, cached or not, since xcodebuild takes the last of two and ours comes last; and it is not
/// `overridden`, since nothing of the agent's was dropped or changed.
#[tokio::test]
async fn the_agents_own_debug_information_format_is_the_only_one_cached_or_not() {
    let r = Rig::new("dsym-agent").await;
    for value in ["dwarf-with-dsym", "dwarf"] {
        let own = format!("{SETTING}{value}");
        for seen in builds(&r, &["build", &own]).await {
            assert_eq!(seen.given, std::slice::from_ref(&own), "{value}");
            assert!(seen.overridden.is_empty(), "{value}: {:?}", seen.overridden);
        }
    }
}

/// An archive is the product kept for later, when a crash is symbolicated from its dSYM: when ours left it without
/// one, one line in the log says so and how to get one, cached or not. An archive with the agent's own value, even
/// `dwarf`, and a build that archives nothing get no line, a test plan named `archive` included.
#[tokio::test]
async fn an_archive_without_the_agents_own_value_says_how_to_get_a_dsym() {
    let r = Rig::new("dsym-archive").await;
    let line = concat!(
        "draftvm: the archive has no dSYM: the build sets DEBUG_INFORMATION_FORMAT=dwarf; ",
        "pass DEBUG_INFORMATION_FORMAT=dwarf-with-dsym for one"
    );
    for seen in builds(&r, &["archive"]).await {
        assert_eq!(seen.notes, [line]);
    }
    for args in [
        &["archive", "DEBUG_INFORMATION_FORMAT=dwarf-with-dsym"][..],
        &["archive", "DEBUG_INFORMATION_FORMAT=dwarf"],
        &["build"],
        &["test", "-testPlan", "archive"],
    ] {
        for seen in builds(&r, args).await {
            assert!(seen.notes.is_empty(), "{args:?}: {:?}", seen.notes);
        }
    }
}
