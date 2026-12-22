//! The request's digest: what moves it, and what does not.

use super::*;
use crate::build::Container;
use crate::buildcache::CacheWanted;
use crate::tests::scratch;

fn request(container: Container) -> BuildRequest {
    BuildRequest {
        container,
        scheme: "App".into(),
        configuration: "Debug".into(),
        destination: "generic/platform=iOS Simulator".into(),
        app: None,
        cache: CacheWanted::On,
        agent_args: vec!["A=1".into(), "B=2".into()],
        env_xcconfig: None,
        default_xcconfig: None,
    }
}

/// The build's home in these tests.
const HOME: &str = "/Users/a";

/// The digest of a build whose home is `HOME`.
fn digest(
    req: &BuildRequest,
    xcconfig: Option<&str>,
    environment: &[(OsString, OsString)],
) -> String {
    super::digest(req, xcconfig, environment, Path::new(HOME))
}

fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs.iter().map(|(k, v)| (k.into(), v.into())).collect()
}

/// A variable's value is its bytes, as xcodebuild is given them: two values that are not UTF-8 and differ are two
/// requests, never one read as replacement characters.
#[test]
fn a_value_that_is_not_utf8_is_keyed_by_its_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let base = request(Container::Project("/w/ios/App.xcodeproj".into()));
    let with = |byte: u8| {
        let value = OsString::from_vec(vec![b'a', byte]);
        digest(&base, None, &[("FLAVOR".into(), value)])
    };
    assert_ne!(with(0xfe), with(0xff));
    // A name too.
    let named = |byte: u8| {
        let name = OsString::from_vec(vec![b'N', byte]);
        digest(&base, None, &[(name, "1".into())])
    };
    assert_ne!(named(0xfe), named(0xff));
}

#[test]
fn each_part_of_the_request_moves_the_digest_and_a_shells_own_variables_do_not() {
    let base = request(Container::Project("/w/ios/App.xcodeproj".into()));
    let env = vars(&[("PATH", "/usr/bin"), ("USE_FRAMEWORKS", "static")]);
    let d = digest(&base, None, &env);
    assert_eq!(d.len(), 64);
    assert_eq!(d, digest(&base, None, &env));
    let mut moved = vec![d.clone()];
    let mut with = |change: &dyn Fn(&mut BuildRequest)| {
        let mut req = base.clone();
        change(&mut req);
        moved.push(digest(&req, None, &env));
    };
    with(&|r| r.container = Container::Workspace("/w/ios/App.xcodeproj".into()));
    with(&|r| r.container = Container::Project("/w/ios/Other.xcodeproj".into()));
    with(&|r| r.destination = "platform=iOS Simulator,id=1".into());
    with(&|r| r.agent_args = vec!["A=1".into()]);
    with(&|r| r.agent_args = vec!["B=2".into(), "A=1".into()]);
    // The same bytes cut at another place are another request.
    with(&|r| r.agent_args = vec!["A=1B".into(), "=2".into()]);
    moved.push(digest(&base, Some("FOO = 1\n"), &env));
    moved.push(digest(&base, None, &vars(&[("PATH", "/usr/bin")])));
    moved.push(digest(
        &base,
        None,
        &vars(&[("PATH", "/usr/bin"), ("USE_FRAMEWORKS", "dynamic")]),
    ));
    // An argument is no variable, and a variable's name is not its value.
    moved.push(digest(
        &base,
        None,
        &vars(&[("PATH", "/usr/bin"), ("static", "USE_FRAMEWORKS")]),
    ));
    let all = moved.len();
    moved.sort();
    moved.dedup();
    assert_eq!(moved.len(), all, "two requests share a digest");
    // The environment's order says nothing, nor do the four variables a shell moves by itself.
    let shell = vars(&[
        ("_", "/usr/bin/env"),
        ("USE_FRAMEWORKS", "static"),
        ("SHLVL", "3"),
        ("PWD", "/w"),
        ("PATH", "/usr/bin"),
        ("OLDPWD", "/"),
    ]);
    assert_eq!(digest(&base, None, &shell), d);
}

/// Two checkouts of one repo at two paths ask for the same thing; outside a checkout the whole path is the name.
#[test]
fn a_container_is_named_by_its_path_below_its_checkouts_top() {
    let top = scratch("bp-request-paths").canonicalize().unwrap();
    for checkout in ["one", "two"] {
        fs::create_dir_all(top.join(checkout).join(".git")).unwrap();
        fs::create_dir_all(top.join(checkout).join("ios/App.xcodeproj")).unwrap();
        fs::create_dir_all(top.join(checkout).join("tv/App.xcodeproj")).unwrap();
    }
    assert_eq!(
        in_checkout(&top.join("one/ios/App.xcodeproj")),
        "ios/App.xcodeproj"
    );
    let of = |path: &str| digest(&request(Container::Project(top.join(path))), None, &[]);
    assert_eq!(of("one/ios/App.xcodeproj"), of("two/ios/App.xcodeproj"));
    assert_ne!(of("one/ios/App.xcodeproj"), of("one/tv/App.xcodeproj"));
    // A container that is itself a checkout's top is named below the checkout above it, never by nothing.
    fs::create_dir_all(top.join("one/ios/App.xcodeproj/.git")).unwrap();
    assert_eq!(
        in_checkout(&top.join("one/ios/App.xcodeproj")),
        "ios/App.xcodeproj"
    );
    let bare = top.join("none/App.xcodeproj");
    assert_eq!(in_checkout(&bare), bare.display().to_string());
}

/// What identifies a terminal, a login or SSH session or an agent harness, and no build step puts in an app, moves
/// no digest, so two sessions of the same request share a pack; a name that only looks like one is keyed: the
/// terminal type and the locale, which tools read, an SSH or Claude variable outside the list, the launching app's
/// bundle id (CoreFoundation reads it), a credential. The spec's names, here, not the code's list.
#[test]
fn a_session_variable_moves_no_digest_and_a_near_miss_does() {
    let base = request(Container::Project("/w/ios/App.xcodeproj".into()));
    let env = vars(&[("PATH", "/usr/bin"), ("USE_FRAMEWORKS", "static")]);
    let d = digest(&base, None, &env);
    let with = |name: &str, value: &str| {
        let mut env = env.clone();
        env.push((name.into(), value.into()));
        digest(&base, None, &env)
    };
    for name in [
        "TERM_SESSION_ID",
        "ITERM_SESSION_ID",
        "ITERM_PROFILE",
        "TERM_PROGRAM",
        "TERM_PROGRAM_VERSION",
        "LC_TERMINAL",
        "LC_TERMINAL_VERSION",
        "COLORFGBG",
        "COLORTERM",
        "SSH_AUTH_SOCK",
        "SSH_AGENT_PID",
        "SSH_CLIENT",
        "SSH_CONNECTION",
        "SSH_TTY",
        "TMUX",
        "TMUX_PANE",
        "STY",
        "WINDOWID",
        "SECURITYSESSIONID",
        "XPC_SERVICE_NAME",
        "XPC_FLAGS",
        "CLAUDECODE",
        "CLAUDE_PID",
        "CLAUDE_EFFORT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "AI_AGENT",
    ] {
        assert_eq!(with(name, "a session's own"), d, "{name} moved the digest");
    }
    for name in [
        "TERM",
        "LC_ALL",
        "LANG",
        "SSH_KEY_PATH",
        "CLAUDE_API_KEY",
        "ITERM",
        "XPC",
        "__CFBundleIdentifier",
        "CODEARTIFACT_AUTH_TOKEN",
        "RCT_NEW_ARCH_ENABLED",
    ] {
        assert_ne!(with(name, "x"), d, "{name} moved nothing");
    }
}

/// Another account's own variables move no digest: its temporary folder, its name and its uid leave the key, and its
/// home is a template where a value's path starts with it (the value's start or after a `:`, up to a `/`, a `:` or
/// the value's end); a path that only begins like the home, or holds the home's path inside another folder's, is
/// keyed as it is.
#[test]
fn another_accounts_own_variables_move_no_digest_and_its_home_is_a_template() {
    let base = request(Container::Project("/w/ios/App.xcodeproj".into()));
    let account = |name: &str, uid: &str, tmp: &str| {
        let home = format!("/Users/{name}");
        let env = vars(&[
            ("PATH", &format!("{home}/.bun/bin:/usr/bin")),
            ("HOME", &home),
            ("GEM_HOME", &format!("{home}/.gem")),
            ("USER", name),
            ("LOGNAME", name),
            ("TMPDIR", tmp),
            ("__CF_USER_TEXT_ENCODING", uid),
        ]);
        super::digest(&base, None, &env, Path::new(&home))
    };
    let a = account("a", "0x1F5:0x0:0x0", "/var/folders/qm/x_r6/T/");
    assert_eq!(a, account("b", "0x1F6:0x0:0x0", "/var/folders/zz/c_0a/T/"));
    let path = |value: &str| digest(&base, None, &vars(&[("PATH", value)]));
    assert_ne!(
        path("/Users/ab/bin"),
        super::digest(
            &base,
            None,
            &vars(&[("PATH", "/Users/cb/bin")]),
            Path::new("/Users/c")
        ),
        "a longer name is no home: /Users/ab is not /Users/a's, nor /Users/cb /Users/c's"
    );
    assert_ne!(
        path("/Users/a/bin"),
        path("/Users/b/bin"),
        "the home is this build's alone"
    );
    let other_home = super::digest(
        &base,
        None,
        &vars(&[("PATH", "/Users/b/bin")]),
        Path::new("/Users/b"),
    );
    assert_eq!(
        path("/Users/a/bin"),
        other_home,
        "each account's own home, templated"
    );
    let mid = |value: &str, home: &str| {
        super::digest(&base, None, &vars(&[("SDK_ROOT", value)]), Path::new(home))
    };
    assert_ne!(
        mid("/Volumes/data/Users/a/sdk", "/Users/a"),
        mid("/Volumes/data/Users/b/sdk", "/Users/b"),
        "a home's path inside another folder's path is that folder's, never the home"
    );
}
