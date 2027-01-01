//! One Mac's world for the wiring's tests: a checkout, a cache root, a device set and the three fake tools.

use super::super::*;
use crate::apppack::checks::tests::{fake_plutil, thin, ARM64_LE, INFO};
use crate::apppack::device::simctl::{Limits, Simctl};
use crate::apppack::device::tests::{fake, Fake, UDID};
use crate::apppack::testrepo::{build_db, Repo};
use crate::build::Container;
use crate::buildcache::CacheWanted;
use crate::tests::scratch;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

/// A fake `xcodebuild` taught what Xcode 27.2 does.
/// - a second `-configuration` is refused;
/// - the app lands in `TARGET_BUILD_DIR`, which defaults to `CONFIGURATION_BUILD_DIR`, to
///   `BUILD_DIR/<CONFIGURATION><EFFECTIVE_PLATFORM_NAME>`, `BUILD_DIR` to `SYMROOT`, `SYMROOT` to the kept tree's
///   `Build/Products`, a command-line setting over the project's (`products-dir` beside the container stands for a
///   project's own `CONFIGURATION_BUILD_DIR`); a custom build location given as user defaults
///   (`-IDEBuildLocationStyle=Custom`) wins over `-derivedDataPath` for the products and the build's own data;
/// - `install` keeps its build data under `ArchiveIntermediates` and puts the app in `DSTROOT`; `clean` deletes the
///   descriptions and the products before the build;
/// - every build that runs, a null, failed or interrupted one too, writes `build.db` and records its build
///   description's signature (one per request: the arguments and where the app goes) in
///   `prior-build-descriptions.txt` unless it is already the last line, the description's manifest naming the app's
///   `<Touch ...>`;
/// - the first build of a project with no `project.xcworkspace` makes `project.xcworkspace/xcshareddata/swiftpm/
///   configuration` in it.
///
/// It logs the kept tree it was given, then leaves `Shopper.app` there from the files beside the script, as its flags
/// there say: `xcb-null` makes nothing (up to date), `xcb-no-description` leaves no description to read (an Xcode
/// that writes none), `xcb-interrupted` stops as SIGINT does (75), `xcb-appex` adds an extension and a nested app,
/// `xcb-crash-cached` crashes the compiler of a cached build, and with `xcb-leaves` leaves a process naming the tree
/// while `xcb-left-hold` exists (at most 60 s); `xcb-rewrites` names a file a script phase writes again, with the
/// bytes it holds, on every build; `xcb-plant` names a file it makes while it runs, as a build phase or another
/// session can make react-native-config's envfile; `xcb-lock` names the kept tree's lock, and it says in
/// `xcb-lock-handed` whether it was handed that lock (a descriptor of the same file), then waits while `xcb-hold` is
/// there, at most 60 s, so a test can ask whether the tree is held mid-build.
const XCODEBUILD: &str = r#"#!/bin/sh
D=$(dirname "$0")
# While it runs, a mark the fake simctl reads: a call that sees it ran beside xcodebuild.
m=$(cat "$D/xcb-marker" 2>/dev/null)
[ -n "$m" ] && { : > "$m"; trap 'rm -f "$m"' EXIT; }
dd=""; conf=""; prev=""; confs=0; project=""; scheme=""; act=build; clean=""
symroot=""; build_dir=""; cbd=""; tbd=""; epn="-iphonesimulator"; style=""; cprod=""; cint=""; dst=""
[ -f products-dir ] && cbd=$(cat products-dir)
for a in "$@"; do
  [ "$prev" = "-derivedDataPath" ] && dd=$a
  [ "$prev" = "-project" ] && project=$a
  [ "$prev" = "-scheme" ] && scheme=$a
  [ "$prev" = "-configuration" ] && { conf=$a; confs=$((confs + 1)); }
  case $a in
    install) act=install;;
    clean) clean=1;;
    SYMROOT=*) symroot=${a#*=};;
    BUILD_DIR=*) build_dir=${a#*=};;
    CONFIGURATION_BUILD_DIR=*) cbd=${a#*=};;
    TARGET_BUILD_DIR=*) tbd=${a#*=};;
    CONFIGURATION=*) setting_conf=${a#*=};;
    EFFECTIVE_PLATFORM_NAME=*) epn=${a#*=};;
    DSTROOT=*) dst=${a#*=};;
    -IDEBuildLocationStyle=*) style=${a#*=};;
    -IDECustomBuildProductsPath=*) cprod=${a#*=};;
    -IDECustomBuildIntermediatesPath=*) cint=${a#*=};;
  esac
  prev=$a
done
echo "$dd" >> "$D/xcb-calls"
[ -e "$D/xcb-left" ] && [ ! -e "$D/xcb-left-ended" ] && echo "$dd" >> "$D/xcb-raced"
if [ -f "$D/xcb-lock" ]; then
  # fstat of each descriptor: macOS's /dev/fd/N names the descriptor, never the file, so `test -ef` cannot tell. With
  # no DEVELOPER_DIR: the runner's is no Xcode here, and /usr/bin/python3, xcrun's shim, fails under it
  env -u DEVELOPER_DIR python3 -I -c 'import os, sys
t = os.stat(sys.argv[1])
def same(fd):
    try:
        s = os.fstat(fd)
    except OSError:
        return False
    return (s.st_dev, s.st_ino) == (t.st_dev, t.st_ino)
print("yes" if any(same(fd) for fd in range(3, 1024)) else "no")' "$(cat "$D/xcb-lock")" > "$D/.xcb-lock-handed"
  mv "$D/.xcb-lock-handed" "$D/xcb-lock-handed"
  n=0; while [ -e "$D/xcb-hold" ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done
fi
echo "${XCODE_XCCONFIG_FILE-unset}" > "$D/xcb-env-xcconfig"
[ "$confs" -gt 1 ] && { echo "xcodebuild: error: option '-configuration' may only be provided once" >&2; exit 64; }
[ -n "$project" ] && [ ! -d "$project/project.xcworkspace" ] && mkdir -p "$project/project.xcworkspace/xcshareddata/swiftpm/configuration"
[ -n "$setting_conf" ] && conf=$setting_conf
data="$dd/Build/Intermediates.noindex/XCBuildData"
products="$dd/Build/Products"
[ "$style" = Custom ] && { products=$cprod; data="$cint/XCBuildData"; }
[ "$act" = install ] && data="$dd/Build/Intermediates.noindex/ArchiveIntermediates/$scheme/IntermediateBuildFilesPath/XCBuildData"
[ -n "$symroot" ] || symroot=$products
[ -n "$build_dir" ] || build_dir=$symroot
[ -n "$cbd" ] || cbd="$build_dir/$conf$epn"
[ -n "$tbd" ] || tbd=$cbd
[ "$act" = install ] && tbd="${dst:-$dd/dst}/Applications"
[ -n "$clean" ] && rm -rf "$data/prior-build-descriptions.txt" "$data"/*.xcbuilddata "$tbd/Shopper.app"
mkdir -p "$data"
touch "$data/build.db"
if [ -e "$D/xcb-no-description" ]; then
  rm -f "$data/prior-build-descriptions.txt"
else
  # One description per request: what it asks and where the app goes; a scheme that builds no app names none.
  sig=$(printf '%032x' "$(printf '%s|%s|%s' "$tbd" "$*" "$(ls "$D" | grep -c '^xcb-no-app$')" | cksum | cut -d' ' -f1)")
  mkdir -p "$data/$sig.xcbuilddata"
  outputs="\"<Touch $tbd/Shopper.app>\""
  [ -e "$D/xcb-two-apps" ] && outputs="$outputs,\"<Touch $tbd/Other.app>\""
  [ -e "$D/xcb-no-app" ] && outputs=""
  printf '{"commands":{"P0:target-App:Debug:Touch":{"outputs":[%s]}}}\n' "$outputs" > "$data/$sig.xcbuilddata/manifest.json"
  [ "$(tail -n 1 "$data/prior-build-descriptions.txt" 2>/dev/null)" = "$sig" ] || echo "$sig" >> "$data/prior-build-descriptions.txt"
fi
[ -e "$D/xcb-slow" ] && sleep 0.3
[ -e "$D/xcb-fails" ] && { echo "/w/App.swift:3:1: error: boom"; exit 65; }
[ -e "$D/xcb-interrupted" ] && { echo "** BUILD INTERRUPTED **"; exit 75; }
# A compiler that crashes only under the compile cache, as Xcode 26.6's swift-frontend did on a pod, printed
# where xcodebuild prints it: the report on stdout, its banner glued to the compiler's message, the verdict on stderr.
case " $* " in *" COMPILATION_CACHE_ENABLE_CACHING=YES "*) [ -e "$D/xcb-crash-cached" ] && [ -e "$D/xcb-leaves" ] && {
  store=$(cat "$D/xcb-store" 2>/dev/null)
  sh -c ': > "$4"; n=0; while [ -e "$5" ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done; : > "$1"; [ -z "$3" ] || { mkdir -p "$3"; : > "$3/left"; }; : > "$2"' _ "$dd/Build/Intermediates.noindex/left.o" "$D/xcb-left-ended" "$store" "$D/xcb-left" "$D/xcb-left-hold" </dev/null >/dev/null 2>&1 &
  n=0; while [ ! -e "$D/xcb-left" ] && [ $n -lt 1200 ]; do sleep 0.01; n=$((n + 1)); done
};;
esac
case " $* " in *" COMPILATION_CACHE_ENABLE_CACHING=YES "*) [ -e "$D/xcb-crash-cached" ] && {
  printf 'Cache miss\nbad_optional_access was thrown in -fno-exceptions modePlease submit a bug report (https://swift.org/contributing/#reporting-bugs) and include the crash backtrace.\nStack dump:\n0.\tProgram arguments: /Dev/usr/bin/swift-frontend -frontend -c /w/Pods/P/A.swift\n1.\tApple Swift version 6.3.3\n'
  printf '** BUILD FAILED **\n' >&2; exit 65; };;
esac
# A dependency's script phase that writes its generated header again on every build, with the same bytes.
[ -f "$D/xcb-rewrites" ] && { f=$(cat "$D/xcb-rewrites"); t=$(mktemp); cat "$f" > "$t"; cat "$t" > "$f"; rm -f "$t"; }
[ -f "$D/xcb-plant" ] && : > "$(cat "$D/xcb-plant")"
[ -e "$D/xcb-null" ] && exit 0
mkdir -p "$tbd"
[ -e "$D/xcb-no-app" ] && exit 0
[ -e "$D/xcb-two-apps" ] && mkdir -p "$tbd/Other.app"
rm -rf "$tbd/Shopper.app" && mkdir "$tbd/Shopper.app"
cp "$D/product-info" "$tbd/Shopper.app/Info.plist"
cp "$D/product-binary" "$tbd/Shopper.app/Shopper"
if [ -e "$D/xcb-appex" ]; then
  mkdir -p "$tbd/Widget.appex" "$tbd/Shopper.app/PlugIns/Widget.appex" "$tbd/Shopper.app/Watch/Face.app"
  echo widget > "$tbd/Widget.appex/Widget"; echo widget > "$tbd/Shopper.app/PlugIns/Widget.appex/Widget"
  echo face > "$tbd/Shopper.app/Watch/Face.app/Face"
fi
[ -f "$D/xcb-script" ] && cp "$D/xcb-script" "$tbd/Shopper.app/Shopper"
echo "** BUILD SUCCEEDED **"
"#;

/// What xcodebuild makes in a project that has no `project.xcworkspace`.
pub(super) const WORKSPACE: &str =
    "ios/App.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/configuration";

/// One Mac's world: a checkout, a cache root, a device set with one booted device, and the three fake tools.
pub(super) struct Rig {
    pub(super) repo: Repo,
    pub(super) root: PathBuf,
    pub(super) sim: Fake,
    /// Where the fake `xcodebuild` and `plutil` and their state are.
    pub(super) bin: PathBuf,
}

impl Rig {
    pub(super) fn new(name: &str) -> Rig {
        let top = scratch(name).canonicalize().unwrap();
        let repo = Repo::at(top.join("ws"));
        repo.write(".gitignore", "node_modules/\n");
        // What npm leaves to say what it installed, without which recipe RN keys nothing.
        repo.write("node_modules/.package-lock.json", "installed");
        repo.write(
            "package.json",
            "{\"dependencies\": {\"react-native\": \"0.87.1\"}}",
        );
        repo.write(
            "package-lock.json",
            "{\n  \"packages\": {\n    \"node_modules/react-native\": {\"version\": \"0.87.1\"}\n  }\n}\n",
        );
        repo.write("ios/Podfile", "pod");
        repo.write("ios/App.xcodeproj/project.pbxproj", "p");
        repo.write("src/App.tsx", "app");
        repo.commit();
        // A checkout that has built before: the folders xcodebuild makes in a project it builds for the first time,
        // which git does not track (`Rig::fresh_checkout` takes them away).
        fs::create_dir_all(repo.dir.join(WORKSPACE)).unwrap();
        let bin = top.join("bin");
        fs::create_dir_all(&bin).unwrap();
        crate::tests::script(&bin.join("xcodebuild"), XCODEBUILD);
        fs::write(bin.join("xcb-calls"), "").unwrap();
        fs::write(bin.join("product-info"), INFO).unwrap();
        fs::write(bin.join("product-binary"), thin(ARM64_LE)).unwrap();
        fake_plutil(&bin);
        let sim = fake(&format!("{name}-sim"));
        fs::write(
            bin.join("xcb-marker"),
            sim.dir.join("xcb-running").display().to_string(),
        )
        .unwrap();
        Rig {
            repo,
            root: top.join("cache"),
            sim,
            bin,
        }
    }

    pub(super) fn cache(&self, lane: &str) -> BuildCache {
        cache_at(&self.root, lane)
    }

    pub(super) fn request(&self, configuration: &str, args: &[&str]) -> BuildRequest {
        request_at(&self.repo.dir, configuration, args)
    }

    pub(super) fn wanted(&self) -> Wanted {
        Wanted {
            device: Some(UDID.parse().unwrap()),
            always: false,
            join: Duration::from_secs(3600),
            environment: vec![("PATH".into(), "/usr/bin".into())],
            tree_wait: Duration::from_secs(3600),
            envfile_wait: Duration::ZERO,
        }
    }

    pub(super) fn tools(&self) -> (PathBuf, PathBuf) {
        (self.bin.join("xcodebuild"), self.bin.join("plutil"))
    }

    /// One `build` of `req` in `lane`, uncached, as its own process would run it: its own runtime, to the end.
    pub(super) fn run(&self, lane: &str, req: &BuildRequest, wanted: &Wanted) -> Outcome {
        self.run_with(lane, req, wanted, |_| {})
    }

    /// `run` with the runner's table changed by `edit` first.
    pub(super) fn run_with(
        &self,
        lane: &str,
        req: &BuildRequest,
        wanted: &Wanted,
        edit: impl FnOnce(&mut Env),
    ) -> Outcome {
        self.run_limited(lane, req, wanted, edit, self.sim.devices.simctl.limits)
    }

    /// `run_with` with `simctl`'s limits as given.
    pub(super) fn run_limited(
        &self,
        lane: &str,
        req: &BuildRequest,
        wanted: &Wanted,
        edit: impl FnOnce(&mut Env),
        limits: Limits,
    ) -> Outcome {
        let cache = self.cache(lane);
        let mut env = cache.env("app", None);
        edit(&mut env);
        fs::create_dir_all(&env.derived_data).unwrap();
        if !env.derived_data.join("Build").exists() {
            build_db(&env.derived_data, &[]);
        }
        let (xcodebuild, plutil) = self.tools();
        let tools = Tools {
            xcodebuild: &xcodebuild,
            plutil: &plutil,
            simctl: Simctl {
                limits,
                ..self.sim.devices.simctl.clone()
            },
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_packed(&tools, req, "app", &env, &cache, wanted, false))
            .unwrap()
    }

    /// A plain Debug build onto the device in `lane`.
    pub(super) fn build(&self, lane: &str) -> Outcome {
        self.run(lane, &self.request("Debug", &[]), &self.wanted())
    }

    /// The checkout as a fresh clone has it: no `project.xcworkspace`, which the first build makes.
    pub(super) fn fresh_checkout(&self) {
        fs::remove_dir_all(self.repo.dir.join("ios/App.xcodeproj/project.xcworkspace")).unwrap();
    }

    pub(super) fn flag(&self, name: &str) {
        fs::write(self.bin.join(name), "").unwrap();
    }

    pub(super) fn xcodebuilds(&self) -> usize {
        fs::read_to_string(self.bin.join("xcb-calls"))
            .unwrap()
            .lines()
            .count()
    }

    pub(super) fn installs(&self) -> String {
        fs::read_to_string(self.sim.dir.join("installs"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// The device as an erase leaves it: it names no container for the app.
    pub(super) fn erase_device(&self) {
        fs::write(self.sim.dir.join("container"), "").unwrap();
    }

    pub(super) fn keys(&self) -> usize {
        fs::read_dir(self.root.join("apps/v1/keys"))
            .unwrap()
            .count()
    }

    pub(super) fn log(&self, lane: &str) -> String {
        let env = self.cache(lane).env("app", None);
        fs::read_to_string(env.derived_data.join(LOG)).unwrap()
    }
}

/// The cache of `lane` under the cache root `root`, as the bin makes it for a build.
pub(super) fn cache_at(root: &Path, lane: &str) -> BuildCache {
    BuildCache {
        root: root.to_path_buf(),
        lane: lane.into(),
        home: format!("/Users/{lane}").into(),
        // As the bin runs: the lane is this process's user, so the agent's xcconfig is read.
        uid: crate::buildcache::this_uid(),
        developer_dir: "/Dev".into(),
        socket: root.join("cas-27B52.sock"),
        xcode_build: "27B52".into(),
        envfile: Some(root.join("envfile").into()),
        checkout: None,
    }
}

/// A build of the checkout at `repo`'s app.
pub(super) fn request_at(repo: &Path, configuration: &str, args: &[&str]) -> BuildRequest {
    BuildRequest {
        container: Container::Project(repo.join("ios/App.xcodeproj")),
        scheme: "App".into(),
        configuration: configuration.into(),
        destination: "generic/platform=iOS Simulator".into(),
        app: None,
        cache: CacheWanted::On,
        agent_args: args.iter().map(|s| s.to_string()).collect(),
        env_xcconfig: None,
        default_xcconfig: None,
    }
}

/// What a build that ran says of the pack.
pub(super) fn built(outcome: &Outcome) -> (&Why, &Packed, &Option<Result<Started, NotStarted>>) {
    match &outcome.pack {
        PackReport::Built {
            why,
            packed,
            device,
            ..
        } => (why, packed, device),
        served => panic!("no build ran: {served:?}"),
    }
}

/// Whether the build's product was installed on the device and started.
pub(super) fn installed(outcome: &Outcome) -> bool {
    matches!(built(outcome).2, Some(Ok(started)) if started.installed.is_some())
}

/// A hit's start on the device.
pub(super) fn served(outcome: &Outcome) -> &Started {
    assert!(
        outcome.build.is_none() && outcome.ok(),
        "no hit: {:?}",
        outcome.pack
    );
    match &outcome.pack {
        PackReport::Served { started, .. } => started,
        built => panic!("a build ran: {built:?}"),
    }
}
