//! The agent's xcconfigs read with the lane's rights: xcodebuild runs as the lane's user, so a file the runner can
//! read and the lane cannot must never reach the lane's build in the copy. The runner reads them only as that user.

use super::*;
use std::os::unix::fs::PermissionsExt;

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// A file only the runner can read (0600, the runner's own) is refused for a lane of another user, as the agent's
/// `-xcconfig` and as `XCODE_XCCONFIG_FILE`, with a line naming both users and nothing of it kept; the same file is read
/// when the runner is the lane's user. A build with no xcconfig reads nothing and is never refused.
#[test]
fn a_file_only_the_runner_can_read_is_refused_for_another_lanes_build() {
    let d = crate::tests::scratch("args-lane");
    let f = d.join("a.xcconfig");
    std::fs::write(&f, "OTHER_CFLAGS = -DRUNNERS_OWN\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
    let me = crate::tests::uid();
    let other = me ^ 1;
    let dev = Path::new("/Dev");
    for (args, env) in [
        (&["-xcconfig", "a.xcconfig"][..], None),
        (&[][..], Some("a.xcconfig")),
    ] {
        let given = || {
            let mut a = filter_agent_args(&argv(args));
            a.env_xcconfig = env.map(String::from);
            a
        };
        let mut a = given();
        let why = a.read_xcconfig(&d, dev, other).unwrap_err();
        assert!(why.contains(&format!("(uid {me})")), "{why}");
        assert!(why.contains(&format!("(uid {other})")), "{why}");
        assert!(a.from_xcconfig.is_empty(), "{:?}", a.from_xcconfig);
        let mut a = given();
        assert!(a.read_xcconfig(&d, dev, me).is_ok(), "{args:?} {env:?}");
        assert_eq!(a.from_xcconfig.len(), 1);
    }
    let mut a = filter_agent_args(&argv(&["build"]));
    assert_eq!(a.read_xcconfig(&d, dev, other), Ok(vec![]));
}
