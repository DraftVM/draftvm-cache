use std::process::Command;

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

#[test]
fn no_verb_and_an_unknown_one_are_refused_with_the_three_verbs() {
    for args in [&[][..], &["--dev"]] {
        let out = Command::new(BIN).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            concat!(
                env!("CARGO_PKG_NAME"),
                ": want cas, cas-stats or build; --help says more\n"
            ),
            "{args:?}"
        );
    }
}
