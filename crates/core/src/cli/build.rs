//! The `build` verb: one build through the build cache, as the current user. It streams xcodebuild's output,
//! prints the result as one JSON line with `--json`, then the `pack:` line and, when a build ran, the result line
//! last. With `--device` the app pack is looked up first: a hit installs and launches the stored app and runs no
//! xcodebuild.

use crate::apppack::checks::{string_at, PLUTIL};
use crate::apppack::device::simctl::{Limits, Simctl, Udid, SIMCTL};
use crate::apppack::flight::PACK_WAIT;
use crate::build::child::BUILD;
use crate::build::pack::{pack_line, run_packed, Tools, Wanted};
use crate::build::TREE_WAIT;
use crate::build::{result_line, times, BuildRequest, Container};
use crate::buildcache::{
    app_key, check_xcode_build, overriding_default, socket_for, this_uid, BuildCache, CacheWanted,
    DEFAULTS_BIN, ENV_XCCONFIG,
};
use crate::cli::Program;
use crate::client::built;
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str = "build (--project | --workspace) <path> --scheme <s> [--configuration Debug] [--destination 'generic/platform=iOS Simulator'] [--lane <name>] [--app <key>] [--cache off] [--device <udid> [--device-set <dir>] [--build always]] [--root ~/.draftvm/cache] [--socket ~/.draftvm/cas-<build>.sock] [--json] [-- <xcodebuild args...>]";

#[derive(Debug)]
struct Args {
    req: BuildRequest,
    lane: Option<String>,
    root: Option<PathBuf>,
    socket: Option<PathBuf>,
    json: bool,
    /// `--device`: the Simulator the app is put on, and whose app pack is looked up; none, no lookup.
    device: Option<Udid>,
    /// `--device-set`: the device set `simctl` reads, the user's default without it.
    device_set: Option<PathBuf>,
    /// `--build always`: no lookup, and the build's product replaces the held pack.
    always: bool,
    /// `--fill`, which only the fill behind a served pack is given (`fill_behind.rs`): the fill's own run.
    fill: bool,
}

/// `build`'s flags; `fill_behind`'s tests read its `--fill` refusals.
fn parse(p: &Program, all: &[String]) -> Result<Args, String> {
    let usage = super::usage(p.name, USAGE);
    let split = all.iter().position(|x| x == "--").unwrap_or(all.len());
    let (a, agent) = (&all[..split], all.get(split + 1..).unwrap_or_default());
    let get = |n: &str| super::args::value(a, n);
    let container = match (get("--project"), get("--workspace")) {
        (Some(p), None) => Container::Project(p.into()),
        (None, Some(w)) => Container::Workspace(w.into()),
        _ => return Err(format!("exactly one of --project and --workspace\n{usage}")),
    };
    let cache = match get("--cache").as_deref() {
        None => CacheWanted::On,
        Some("off") => CacheWanted::Off,
        Some(x) => return Err(format!("--cache takes only off, not {x}\n{usage}")),
    };
    let req = BuildRequest {
        container,
        scheme: get("--scheme").ok_or_else(|| format!("--scheme is missing\n{usage}"))?,
        configuration: get("--configuration").unwrap_or_else(|| "Debug".into()),
        destination: get("--destination")
            .unwrap_or_else(|| "generic/platform=iOS Simulator".into()),
        app: get("--app"),
        cache,
        agent_args: agent.to_vec(),
        env_xcconfig: None,
        default_xcconfig: None,
    };
    let json = a.iter().any(|x| x == "--json");
    let device = get("--device")
        .map(|d| d.parse::<Udid>())
        .transpose()
        .map_err(|why| format!("--device: {why}\n{usage}"))?;
    let always = match get("--build").as_deref() {
        None => false,
        Some("always") => true,
        Some(x) => return Err(format!("--build takes only always, not {x}\n{usage}")),
    };
    let device_set = get("--device-set").map(PathBuf::from);
    let fill = a.iter().any(|x| x == super::fill_behind::FILL);
    if fill && device.is_some() {
        return Err(format!("--fill takes no --device\n{usage}"));
    }
    if device.is_none() && (always || device_set.is_some()) {
        return Err(format!(
            "--build always and --device-set go with --device\n{usage}"
        ));
    }
    Ok(Args {
        req,
        device,
        device_set,
        always,
        fill,
        lane: get("--lane"),
        root: get("--root").map(PathBuf::from),
        socket: get("--socket").map(PathBuf::from),
        json,
    })
}

/// The `Build version` line of `xcodebuild -version`: `27B52`.
fn xcode_build(version: &str) -> Result<String, String> {
    let xb = version
        .lines()
        .find_map(|l| l.strip_prefix("Build version "))
        .map(|b| b.trim().to_string())
        .ok_or("xcodebuild -version printed no Build version")?;
    check_xcode_build(&xb)?;
    Ok(xb)
}

/// The Xcode build of `developer_dir`: its bundle's `ProductBuildVersion`, which `xcodebuild -version` prints as its
/// `Build version`, read from `version.plist` via `checks::string_at` (in-process CoreFoundation on macOS, `plutil`
/// elsewhere) where `xcodebuild -version` takes 73 ms of every build. `version` runs the tool, and only for a folder
/// that is no Xcode bundle's (`<x>.app` or its `Contents/Developer`), whose plist does not read, or whose value does
/// not pass `check_xcode_build`.
fn xcode_build_of(
    developer_dir: &Path,
    plutil: &Path,
    version: impl FnOnce() -> io::Result<String>,
) -> Result<String, Box<dyn Error>> {
    let app = match developer_dir.extension() {
        Some(ext) if ext == "app" => Some(developer_dir),
        _ if developer_dir.ends_with("Contents/Developer") => developer_dir
            .parent()
            .and_then(Path::parent)
            .filter(|app| app.extension().is_some_and(|ext| ext == "app")),
        _ => None,
    };
    let plist = app.map(|app| app.join("Contents/version.plist"));
    let read = plist.and_then(|plist| {
        let xb = string_at(plutil, &plist, "ProductBuildVersion").ok()?;
        check_xcode_build(&xb).is_ok().then_some(xb)
    });
    match read {
        Some(xb) => Ok(xb),
        None => Ok(xcode_build(&version()?)?),
    }
}

/// True when the build passed.
pub(super) fn main(p: &Program, all: &[String]) -> Result<bool, Box<dyn Error>> {
    let home = super::args::home()?;
    let mut a = parse(p, all)?;
    // Refused here, before any probe, as the home is above.
    let root = super::args::root(a.root.take().unwrap_or_else(|| home.join(".draftvm/cache")))?;
    a.req.env_xcconfig = std::env::var_os(ENV_XCCONFIG).map(|v| v.to_string_lossy().into_owned());
    // The lane's user, this process's: whose default is read and whose counts the build reads.
    let uid = this_uid();
    a.req.default_xcconfig = overriding_default(&defaults_bin(), uid)?;
    let developer_dir = std::env::var("DEVELOPER_DIR")
        .map_err(|_| "DEVELOPER_DIR is unset: run export DEVELOPER_DIR=$(xcode-select -p)")?;
    let xcode_build = xcode_build_of(Path::new(&developer_dir), Path::new(PLUTIL), || {
        let version = crate::one_spawn::output(Command::new("xcodebuild").arg("-version"))?;
        Ok(String::from_utf8_lossy(&version.stdout).into_owned())
    })?;
    let lane = super::args::lane(a.lane)?;
    let path = match &a.req.container {
        Container::Project(p) | Container::Workspace(p) => p.clone(),
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut git = Command::new("git");
    git.arg("-C").arg(dir).args(["remote", "get-url", "origin"]);
    let remote = crate::one_spawn::output(&mut git)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let app = app_key(a.req.app.as_deref(), remote.as_deref(), &path);
    // After the short probes above, which keep the default actions (a stop during them ends them with this process), and
    // before the runtime starts its threads, so they inherit the mask and only the signal thread takes a stop.
    let stops = super::signals::block_stop_signals()?;
    let (finished, finish) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || super::signals::stop_build(stops, finish))?;
    // The checkout the cached settings map, so another checkout of the app shares its keys; a build that asked for no
    // cache maps nothing. After the mask, as the git run starts threads of its own; its child inherits the three
    // blocked stops, so a stop during the probe ends this process at once and git, one `rev-parse`, ends by itself.
    let checkout = (a.req.cache != CacheWanted::Off)
        .then(|| crate::apppack::checkout_root(dir))
        .flatten();
    let cache = BuildCache {
        root,
        // The service of the Xcode build DEVELOPER_DIR names, which `prepare` checks it serves.
        socket: a
            .socket
            .unwrap_or_else(|| socket_for(&home.join(".draftvm"), &xcode_build)),
        lane,
        home,
        uid,
        developer_dir: developer_dir.into(),
        xcode_build,
        envfile: p.envfile_path(),
        checkout,
    };
    let passed = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let env = cache.prepare(&app, a.req.cache).await?;
            if a.fill {
                return Ok(
                    super::fill_behind::run(Path::new("xcodebuild"), &a.req, &env, &cache).await?,
                );
            }
            let tools = Tools {
                xcodebuild: Path::new("xcodebuild"),
                plutil: Path::new(PLUTIL),
                simctl: Simctl {
                    bin: simctl_bin(),
                    set: a.device_set,
                    limits: Limits::REAL,
                },
            };
            let wanted = wanted(a.device, a.always);
            let r = run_packed(&tools, &a.req, &app, &env, &cache, &wanted, true).await?;
            if a.json {
                println!("{}", r.to_json());
            }
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            println!(
                "{}",
                pack_line(&r.pack, now.map_or(0, |d| d.as_millis() as u64))
            );
            super::fill_behind::after(&r, (&a.req, &app), &env, &cache, &mut io::stderr());
            if let Some(build) = &r.build {
                println!("{}", result_line(build, &times(&env.derived_data)));
            }
            // After the lines, so a caller reading the stream has its answer first; one waiting for the exit waits at
            // most `RECORD_TIMEOUT` more, and a record that fails is a count lost, never a failed build.
            crate::client::record(&cache.socket, built(&r)).await;
            Ok(r.ok())
        });
    // A stop owns the exit: the signal thread exits 128 plus the signal once xcodebuild is gone, so the build's own
    // answer (a stopped build fails, or is refused) never races it with another code.
    if BUILD.stopping().is_some() {
        // The signal thread may exit now: what the stopped build wrote is in its log.
        let _told = finished.send(());
        loop {
            std::thread::park();
        }
    }
    passed
}

/// What the flags ask of the pack, with this process's environment and the waits.
fn wanted(device: Option<Udid>, always: bool) -> Wanted {
    Wanted {
        device,
        always,
        join: PACK_WAIT,
        environment: std::env::vars_os().collect(),
        tree_wait: TREE_WAIT,
    }
}

/// The `simctl` to run: CoreSimulator's own binary, never `xcrun`'s or an Xcode stub found on `PATH`. A debug build,
/// the one `cargo test` runs, takes a fake from `DRAFTVM_TEST_SIMCTL` for the binaries' process tests; a release
/// build never reads it.
fn simctl_bin() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(fake) = std::env::var_os("DRAFTVM_TEST_SIMCTL") {
        return fake.into();
    }
    SIMCTL.into()
}

/// The `defaults` the build user's default is read through: the system's own, never one found on `PATH` (core's
/// `DEFAULTS_BIN`). A debug build takes a fake from `DRAFTVM_TEST_DEFAULTS` for the binaries' process tests, as
/// `simctl_bin` does; a release build never reads it.
fn defaults_bin() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(fake) = std::env::var_os("DRAFTVM_TEST_DEFAULTS") {
        return fake.into();
    }
    DEFAULTS_BIN.into()
}

#[cfg(test)]
mod tests;
