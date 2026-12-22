//! Each verb's first refusal as a process, and `cas-stats`' refusal of an unknown argument: its reason and its whole
//! usage line, byte for byte as main printed them before the verbs moved into core, so the move and the program name
//! a caller passes change no byte.

use std::process::Command;

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

#[test]
fn the_first_refusal_of_each_verb_is_its_line_and_its_usage_byte_for_byte() {
    let name = env!("CARGO_PKG_NAME");
    for (args, why, usage) in [
        (
            &["cas"][..],
            "exactly one of --socket and --launchd-socket",
            "cas --root <cache root> --xcode-build <build> (--socket <path> | --launchd-socket <name>) [--log <file>] \
             [--store-bytes <n>] [--gradle-listen <loopback ip:port> --gradle-secret <file> (with --xcode-build gradle)]",
        ),
        (
            &["cas-stats"],
            "--socket is missing",
            "cas-stats --socket <path> [--json]",
        ),
        (
            &["cas-stats", "-x"],
            "unknown argument -x",
            "cas-stats --socket <path> [--json]",
        ),
        (
            &["build"],
            "exactly one of --project and --workspace",
            "build (--project | --workspace) <path> --scheme <s> [--configuration Debug] [--destination \
             'generic/platform=iOS Simulator'] [--lane <name>] [--app <key>] [--cache off] [--device <udid> \
             [--device-set <dir>] [--build always]] [--root ~/.draftvm/cache] [--socket ~/.draftvm/cas-<build>.sock] \
             [--json] [-- <xcodebuild args...>]",
        ),
    ] {
        let out = Command::new(BIN)
            .args(args)
            .env("HOME", "/h")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!("{name}: {why}\nusage: {name} {usage}\n"),
            "{args:?}"
        );
    }
}
