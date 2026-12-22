//! The envfile guard's path is the caller's. This test binary is a third caller of `cli`, beside the two binaries: it
//! passes a path of its own, plants a file there and sees `build` refused before xcodebuild, then builds once the
//! file is gone. No test may stand at the host's own path, `/private/tmp/envfile`, which every session of a Mac
//! shares, so this is the one run of the guard's wiring through a verb. A test binary of its own: its child is this
//! binary again.

#![allow(clippy::disallowed_methods)]

// The helpers unwrap as the test does: clippy's test allowance reaches a cfg(test) module, not a free helper.
#[cfg(test)]
mod envfile {
    use draftvm_cache_core::cli::{run, Program};
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Output};

    /// Set in the child to the test's folder: the child runs the build, the parent judges it.
    const CHILD: &str = "DRAFTVM_TEST_CLI_ENVFILE";

    /// `-version` names 27B52; a build passes and leaves `built` beside its folder, so the parent sees whether it ran.
    const XCODEBUILD: &str = "#!/bin/sh
    if [ \"$1\" = -version ]; then echo 'Xcode 27.2'; echo 'Build version 27B52'; exit 0; fi
    touch \"$(dirname \"$0\")/../built\"
    echo '** BUILD SUCCEEDED **'
    ";

    /// The child's build: `cli::run` with the envfile at `<dir>/envfile`, exiting 0 when it passed, 1 when it failed and 2
    /// for anything else, an error or no verb.
    fn build_in(dir: &Path) -> ! {
        let envfile = dir.join("envfile");
        let p = Program {
            name: "t",
            envfile: envfile.to_str(),
            beside: None,
        };
        let path = |name: &str| dir.join(name).display().to_string();
        let argv = [
            "build".to_string(),
            "--project".into(),
            path("App.xcodeproj"),
            "--scheme".into(),
            "App".into(),
            "--lane".into(),
            "t".into(),
            "--cache".into(),
            "off".into(),
            "--root".into(),
            path("cache"),
            "--socket".into(),
            path("cas.sock"),
        ];
        let code = match run(&p, &argv) {
            Some(Ok(true)) => 0,
            Some(Ok(false)) => 1,
            Some(Err(e)) => {
                eprintln!("t: {e}");
                2
            }
            None => 2,
        };
        std::process::exit(code)
    }

    /// `text` at `path`, mode 755, written by a child `sh`.
    fn script(path: &Path, text: &str) {
        let written = Command::new("/bin/sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                "sh",
                text,
            ])
            .arg(path)
            .status()
            .unwrap();
        assert!(written.success(), "{} was not written", path.display());
    }

    /// The child's run: its exit code and stdout, which carries the build's lines (`--nocapture`).
    fn child(dir: &Path) -> (Option<i32>, String) {
        let out: Output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "envfile::a_build_is_refused_while_a_file_is_at_the_path_its_caller_passes_and_runs_without_one",
                "--nocapture",
            ])
            .env(CHILD, dir)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", dir.join("bin").display()),
            )
            .env("HOME", dir)
            .env("DEVELOPER_DIR", "/nonexistent")
            // No `defaults` there: no default read, on any OS (core's `read_all` takes a missing program as none set).
            .env("DRAFTVM_TEST_DEFAULTS", dir.join("no-defaults"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        (out.status.code(), said.into_owned())
    }

    /// With a file at the caller's path the build is refused, `off (envfile_refused)`, and xcodebuild never runs; with
    /// none, the same build runs and passes, so nothing else refuses it.
    #[test]
    fn a_build_is_refused_while_a_file_is_at_the_path_its_caller_passes_and_runs_without_one() {
        if let Some(dir) = std::env::var_os(CHILD) {
            build_in(Path::new(&dir));
        }
        let dir = std::env::temp_dir().join(format!("dvc-cli-envfile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        script(&dir.join("bin/xcodebuild"), XCODEBUILD);
        // A link stands for another user's file: both are refused, and a test cannot make the second.
        std::os::unix::fs::symlink(dir.join("nothing"), dir.join("envfile")).unwrap();
        let (code, said) = child(&dir);
        assert_eq!(code, Some(1), "{said}");
        assert!(said.contains("(envfile_refused)"), "{said}");
        assert!(
            !dir.join("built").exists(),
            "xcodebuild ran beside the file: {said}"
        );
        fs::remove_file(dir.join("envfile")).unwrap();
        let (code, said) = child(&dir);
        assert_eq!(code, Some(0), "{said}");
        assert!(!said.contains("envfile_refused"), "{said}");
        assert!(dir.join("built").exists(), "{said}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
