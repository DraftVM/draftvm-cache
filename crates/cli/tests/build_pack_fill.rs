//! The fill behind a served app pack as processes, end to end on fakes and a live `cas`: lane `t` builds and packs
//! the app; lane `u`, its kept tree empty, is served that pack and returns while the fill it started still builds;
//! the fill fills lane `u`'s tree and keeps its time; a hit while it builds and lane `u`'s next hit, which quotes no
//! time since no edit was built there yet, start no second fill; and a native edit made while a fill builds waits for it,
//! never stopping it, then builds in the tree it filled. macOS only, as `build_pack_hit.rs`: the product's facts are
//! read by `/usr/bin/plutil` and its learned inputs from a `build.db` the system's `sqlite3` writes.
#![cfg(target_os = "macos")]

#[cfg(test)]
#[path = "common/probe.rs"]
mod probe;

// The helpers unwrap as the tests do: clippy's test allowance reaches a cfg(test) module, not a free helper.
#[cfg(test)]
mod fill {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Output, Stdio};
    use std::time::{Duration, Instant};

    use super::probe::{self, UDID};

    const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

    /// True once `f` holds, polled for at most 120 s, a bound that only ends a hang (rule 16).
    fn within(mut f: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(120);
        while Instant::now() < until {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// The test's folder, its service and the device's app: all gone when it drops, the fill's xcodebuild let go first.
    struct Rig {
        root: PathBuf,
        developer_dir: String,
        svc: Option<Child>,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.root.join("hold"));
            let _ = fs::remove_file(self.root.join("sim/alive"));
            if let Some(mut svc) = self.svc.take() {
                // SAFETY: kill(2) on the pid of a child this rig holds unwaited.
                unsafe { libc::kill(svc.id() as i32, libc::SIGTERM) };
                let _ = svc.wait();
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl Rig {
        fn build(&self, lane: &str) -> Output {
            self.command(lane).output().unwrap()
        }

        fn command(&self, lane: &str) -> Command {
            let mut cmd = Command::new(BIN);
            cmd.args(["build", "--project"])
                .arg(self.root.join("ws/App.xcodeproj"))
                .args(["--scheme", "App", "--lane", lane, "--app", "shop"])
                .args(["--device", UDID, "--root"])
                .arg(self.root.join("cache"))
                .arg("--socket")
                .arg(self.root.join("cas.sock"))
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
                )
                .env("HOME", &self.root)
                .env("DEVELOPER_DIR", &self.developer_dir)
                .env("DRAFTVM_TEST_SIMCTL", self.root.join("sim/simctl"));
            cmd
        }

        fn calls(&self) -> Vec<String> {
            fs::read_to_string(self.root.join("xcb-calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    /// A rig of its own under `name`: the tests of this file run at once in one process.
    fn rig(name: &str) -> (Rig, String) {
        let (root, developer_dir, xcode_build) = probe::lay(&format!("dvw-fill-{name}"));
        // The service of the Xcode build the tool reads, so the builds get the cache's settings.
        let socket = root.join("cas.sock");
        let svc = Command::new(BIN)
            .args(["cas", "--root"])
            .arg(root.join("cache"))
            .args(["--xcode-build", &xcode_build, "--socket"])
            .arg(&socket)
            .spawn()
            .unwrap();
        let rig = Rig {
            root,
            developer_dir,
            svc: Some(svc),
        };
        let answered = within(|| std::os::unix::net::UnixStream::connect(&socket).is_ok());
        assert!(answered, "the service never answered");
        (rig, xcode_build)
    }

    fn text(out: &[u8]) -> String {
        String::from_utf8_lossy(out).into_owned()
    }

    #[test]
    fn a_hit_into_an_empty_lane_returns_while_its_fill_builds_and_the_next_hit_quotes_no_whole_build(
    ) {
        let (rig, xcode_build) = rig("hit");
        let first = rig.build("t");
        assert!(first.status.success(), "{first:?}");
        assert_eq!(rig.calls().len(), 1, "lane t built");

        // The fill's xcodebuild is held: the hit returns all the same.
        fs::write(rig.root.join("hold"), "").unwrap();
        let hit = rig.build("u");
        assert!(hit.status.success(), "{hit:?}");
        let (out, err) = (text(&hit.stdout), text(&hit.stderr));
        let pack = out.lines().last().unwrap_or_default();
        assert!(
            pack.starts_with("pack: hit, native inputs unchanged since lane t's build ")
                && pack.ends_with(
                    " no xcodebuild ran; a native change builds; --build always rebuilds"
                ),
            "lane u never built, so no time: {pack}"
        );
        let started = err
            .lines()
            .find_map(|l| l.strip_prefix("fill: started behind the app pack (pid "))
            .and_then(|l| l.split(')').next())
            .and_then(|pid| pid.parse::<i32>().ok());
        let Some(fill) = started else {
            panic!("no fill started: {err}")
        };
        let lane = rig.root.join("cache/derived/u/shop");
        let derived = lane.join(&xcode_build);
        assert!(
            within(|| rig.calls().iter().any(|c| Path::new(c) == derived)),
            "the fill's xcodebuild never ran in lane u's tree: {:?}",
            rig.calls()
        );
        // A second hit while the fill holds the tree is served and starts no fill of its own.
        let during = rig.build("u");
        assert!(during.status.success(), "{during:?}");
        assert!(
            !text(&during.stderr).contains("fill:"),
            "a fill beside the fill: {during:?}"
        );
        let last = lane.join(format!("draftvm-last-build-{xcode_build}"));
        assert!(!last.exists(), "kept before the fill's build ended");

        fs::remove_file(rig.root.join("hold")).unwrap();
        // SAFETY: kill(2) with signal 0 only asks whether the fill, which launchd reaps, still runs.
        let gone = within(|| last.exists() && unsafe { libc::kill(fill, 0) } != 0);
        assert!(gone, "the fill kept no time, or never ended");
        let log = fs::read_to_string(lane.join(format!("draftvm-fill-{xcode_build}.log"))).unwrap();
        assert!(log.starts_with("cache: "), "the fill's result line: {log}");

        let second = rig.build("u");
        assert!(second.status.success(), "{second:?}");
        let pack = text(&second.stdout);
        let pack = pack.lines().last().unwrap_or_default();
        assert!(
            pack.ends_with("no xcodebuild ran; a native change builds; --build always rebuilds"),
            "{pack}"
        );
        assert!(
            !text(&second.stderr).contains("fill:"),
            "a second fill: {second:?}"
        );
        assert_eq!(rig.calls().len(), 2, "lane t's build and the fill's");
    }

    /// A native edit made while lane v's fill builds waits for the fill as for any build of the tree, and says so;
    /// the fill is never signalled, ends on its own and keeps its time, and the edit's build then runs in the filled
    /// tree. A stop would leave the fill's compilers writing over the edit's.
    #[test]
    fn a_native_edit_during_the_fill_waits_for_it_and_then_builds_in_its_tree() {
        let (rig, xcode_build) = rig("edit");
        assert!(rig.build("t").status.success());
        fs::write(rig.root.join("hold"), "").unwrap();
        let hit = rig.build("v");
        let err = text(&hit.stderr);
        let fill = err
            .lines()
            .find_map(|l| l.strip_prefix("fill: started behind the app pack (pid "))
            .and_then(|l| l.split(')').next())
            .and_then(|pid| pid.parse::<i32>().ok())
            .unwrap_or_else(|| panic!("no fill started: {err}"));
        let lane = rig.root.join("cache/derived/v/shop");
        let derived = lane.join(&xcode_build);
        let in_v = || {
            rig.calls()
                .iter()
                .filter(|c| Path::new(c) == derived)
                .count()
        };
        assert!(
            within(|| in_v() == 1),
            "the fill's xcodebuild: {:?}",
            rig.calls()
        );

        // The agent's native edit, then its build of lane v, which finds the tree held.
        fs::write(
            rig.root.join("ws/App.xcodeproj/project.pbxproj"),
            "// project 2\n",
        )
        .unwrap();
        let said = rig.root.join("edit.out");
        let mut edit = rig
            .command("v")
            .stdout(fs::File::create(&said).unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let waits = within(|| {
            fs::read_to_string(&said).is_ok_and(|o| o.contains("another build holds the kept tree"))
        });
        assert!(waits, "{:?}", fs::read_to_string(&said));
        // SAFETY: kill(2) with signal 0 only asks whether the fill, which launchd reaps, still runs.
        assert_eq!(unsafe { libc::kill(fill, 0) }, 0, "the fill was stopped");
        assert_eq!(in_v(), 1, "the edit's build ran beside the fill");

        fs::remove_file(rig.root.join("hold")).unwrap();
        assert!(
            edit.wait().unwrap().success(),
            "{:?}",
            fs::read_to_string(&said)
        );
        let log = fs::read_to_string(lane.join(format!("draftvm-fill-{xcode_build}.log"))).unwrap();
        assert!(log.starts_with("cache: "), "the fill ran to its end: {log}");
        assert!(lane
            .join(format!("draftvm-last-build-{xcode_build}"))
            .exists());
        let calls = rig.calls();
        assert_eq!(
            calls.len(),
            3,
            "lane t's build, the fill's, then the edit's: {calls:?}"
        );
        assert_eq!(in_v(), 2, "the fill's and the edit's in lane v's tree");
    }

    /// Lane t builds one native state, then another; back at the first its hit says in `--json` that a fill started
    /// since the tree is behind, the fill builds in the tree, and the next hit starts none.
    #[test]
    fn a_hit_into_a_tree_built_at_another_state_starts_one_fill_and_says_so() {
        let (rig, _) = rig("behind");
        let project = rig.root.join("ws/App.xcodeproj/project.pbxproj");
        assert!(rig.build("t").status.success());
        fs::write(&project, "// project 2\n").unwrap();
        assert!(rig.build("t").status.success());
        fs::write(&project, "// project\n").unwrap();
        assert_eq!(rig.calls().len(), 2);
        let hit = |after: &str| {
            let out = rig.command("t").arg("--json").output().unwrap();
            assert!(out.status.success(), "{after}: {out:?}");
            let said = text(&out.stdout);
            let line = said
                .lines()
                .find(|l| l.starts_with('{'))
                .unwrap_or_default();
            assert!(line.contains("\"status\":\"hit\""), "{after}: {said}");
            line.to_string()
        };
        let first = hit("behind");
        assert!(first.contains("\"reason\":\"tree_behind\""), "{first}");
        let pid = first
            .split("\"pid\":")
            .nth(1)
            .and_then(|l| l.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|pid| pid.parse::<i32>().ok())
            .unwrap_or_else(|| panic!("no fill's pid: {first}"));
        // SAFETY: kill(2) with signal 0 only asks whether the fill, which launchd reaps, still runs.
        let gone = within(|| rig.calls().len() == 3 && unsafe { libc::kill(pid, 0) } != 0);
        assert!(
            gone,
            "the fill never built or never ended: {:?}",
            rig.calls()
        );
        let second = hit("filled");
        assert!(!second.contains("\"fill\""), "a second fill: {second}");
        assert_eq!(rig.calls().len(), 3);
    }
}
