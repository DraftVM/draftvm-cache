//! `simctl`, one bounded call at a time: the listing, `install`, `launch` and `get_app_container`, and a booted
//! device read from CoreSimulator's own record of it instead of the listing. A call that fails is the agent's to read
//! (its stderr); only a `simctl` that cannot run is an error.

use crate::apppack::checks::Version;
use crate::apppack::flight::Flight;
use crate::build::child::BUILD;
use crate::proc::kill_group;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// CoreSimulator's own binary, never `xcrun simctl` or an Xcode's stub; it runs under the caller's `DEVELOPER_DIR`,
/// the build's.
pub(crate) const SIMCTL: &str =
    "/Library/Developer/PrivateFrameworks/CoreSimulator.framework/Versions/A/Resources/bin/simctl";

/// The longest each verb may take, and how long a launch is watched. A field of `Simctl`, so a test against a fake on
/// a loaded host waits as long as the fake needs and no verdict rests on a limit; the watch decides one, so a fake's
/// launch takes one look and the watch's own tests take `REAL`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// A listing, and the question where an app's container is.
    pub list: Duration,
    pub install: Duration,
    pub launch: Duration,
    /// What a build waits for another's turn on its device beyond an install and a launch at their limits: the
    /// watch and the record, so the wait outlasts any one turn.
    pub slack: Duration,
    /// How long a launched app is watched before the launch counts (`Devices::start`): an app gone within it crashed.
    pub launch_watch: Duration,
}

impl Limits {
    /// The real tool's: an order of magnitude over what each verb takes (a listing in tens of milliseconds; an
    /// install 0.9 s and 2.2 to 5.6 s for a 300 MB app; a launch 0.3 to 0.6 s), so only a call that will never answer
    /// (a stopped device, a dead CoreSimulatorService) reaches it.
    pub(crate) const REAL: Limits = Limits {
        list: Duration::from_secs(20),
        install: Duration::from_secs(120),
        launch: Duration::from_secs(60),
        slack: Duration::from_secs(20),
        launch_watch: Duration::from_millis(500),
    };
}

/// How often a running call is asked whether it ended: a call's time is read at most this much long.
const POLL: Duration = Duration::from_millis(2);

/// How much of a failed call's stderr the agent is shown, from its end.
const STDERR_TAIL: usize = 2000;

/// The most of a call's output that is read back: a listing is about 600 bytes a device, so over 25,000 devices.
const OUTPUT_MAX: u64 = 16 << 20;

/// CoreSimulator's own record of a device, `<set>/<udid>/device.plist`, read by the platform's PlistBuddy in 3 ms
/// where `simctl list devices -j` is 80 to 90 ms of every build; the keys it prints, a line each.
const PLIST_BUDDY: &str = "/usr/libexec/PlistBuddy";
const RECORD_KEYS: [&str; 5] = ["UDID", "state", "isDeleted", "runtime", "deviceType"];

/// A booted device of `udid`, from PlistBuddy's lines for its record in `RECORD_KEYS`' order: state 3 is
/// CoreSimulator's Booted. Anything else, another state included, is `None`: the listing answers it.
fn booted(printed: &str, udid: &Udid) -> Option<Device> {
    let lines: Vec<&str> = printed.lines().collect();
    let [id, state, deleted, runtime, device_type] = lines.as_slice() else {
        return None;
    };
    let ours = id.eq_ignore_ascii_case(udid.as_str()) && *state == "3" && *deleted == "false";
    let named = runtime.starts_with("com.apple.CoreSimulator.SimRuntime.")
        && device_type.starts_with("com.apple.CoreSimulator.SimDeviceType.");
    (ours && named).then(|| Device {
        device_type: device_type.to_string(),
        runtime: runtime.to_string(),
        booted: true,
    })
}

/// A device's id as `simctl` prints it: 8-4-4-4-12 hex digits, upper case. Parsed where it enters, so it is a file
/// name and an argument by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Udid(String);

impl Udid {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Udid {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let groups: Vec<&str> = s.split('-').collect();
        let shaped = groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
            && groups
                .iter()
                .all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()));
        match shaped {
            true => Ok(Udid(s.to_ascii_uppercase())),
            false => Err(format!("{s:?} is not a device id (8-4-4-4-12 hex digits)")),
        }
    }
}

/// What the pack key and the checks need of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// `com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro`.
    pub(crate) device_type: String,
    /// `com.apple.CoreSimulator.SimRuntime.iOS-27-0`.
    pub(crate) runtime: String,
    pub(crate) booted: bool,
}

impl Device {
    /// The runtime's iOS version, from its identifier; `None` for another platform's runtime.
    pub(crate) fn ios(&self) -> Option<Version> {
        self.runtime
            .strip_prefix("com.apple.CoreSimulator.SimRuntime.iOS-")?
            .replace('-', ".")
            .parse()
            .ok()
    }
}

/// `simctl list devices -j`: the devices of each runtime. Other keys are not read.
#[derive(Deserialize)]
struct Listing {
    devices: BTreeMap<String, Vec<Listed>>,
}

#[derive(Deserialize)]
struct Listed {
    udid: String,
    state: String,
    #[serde(rename = "deviceTypeIdentifier")]
    device_type: String,
}

/// Why a call that ran did not do its job: the end of its stderr, or that it was stopped at its limit.
type Refused = String;

/// A launched app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Launched {
    pub pid: libc::pid_t,
    pub took: Duration,
}

/// The `simctl` to run and the device set it reads: `None` is the user's default set.
#[derive(Debug, Clone)]
pub struct Simctl {
    pub bin: PathBuf,
    pub set: Option<PathBuf>,
    pub limits: Limits,
}

impl Simctl {
    /// The device `udid` of this set, `None` when the set has none: a booted one from its record, any other from the
    /// listing.
    pub fn device(&self, udid: &Udid) -> io::Result<Option<Device>> {
        if let Some(device) = self.booted_by_its_record(udid) {
            return Ok(Some(device));
        }
        let json = self
            .call(&["list", "devices", "-j"], self.limits.list, None)?
            .map_err(|why| io::Error::other(format!("simctl list devices: {why}")))?
            .0;
        let listing: Listing = serde_json::from_str(&json).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("simctl list devices -j: {e}"),
            )
        })?;
        Ok(listing.devices.into_iter().find_map(|(runtime, devices)| {
            let d = devices
                .into_iter()
                .find(|d| d.udid.eq_ignore_ascii_case(udid.as_str()))?;
            Some(Device {
                device_type: d.device_type,
                runtime,
                booted: d.state == "Booted",
            })
        }))
    }

    /// The device, when CoreSimulator's record of it in this set says it is booted (`booted`); no set (the user's
    /// default, whose folder only `$HOME` would give, and nothing deep reads the environment: build-cache rule 20), no
    /// record, another state, a key missing or a PlistBuddy that fails or outlasts the listing's limit is `None`, and
    /// the listing answers.
    fn booted_by_its_record(&self, udid: &Udid) -> Option<Device> {
        // After a stop nothing starts: PlistBuddy is no `simctl` call that `BUILD` refuses, so the listing, refused,
        // says why.
        if BUILD.stopping().is_some() {
            return None;
        }
        let set = self.set.as_ref()?;
        let mut cmd = Command::new(PLIST_BUDDY);
        for key in RECORD_KEYS {
            cmd.arg("-c").arg(format!("Print :{key}"));
        }
        cmd.arg(set.join(udid.as_str()).join("device.plist"));
        let printed = crate::proc::run("PlistBuddy", &mut cmd, b"", self.limits.list, 4096);
        booted(&String::from_utf8(printed.ok()?).ok()?, udid)
    }

    /// `simctl install <udid> <app>`: how long it took. `turn`, the device's lock, is handed to the call (here and in
    /// `launch` and `container`), so a build killed during it leaves the device held until the call ends too.
    pub(crate) fn install(
        &self,
        udid: &Udid,
        app: &Path,
        turn: Option<&Flight>,
    ) -> io::Result<Result<Duration, Refused>> {
        let app = app.to_string_lossy();
        Ok(self
            .call(&["install", udid.as_str(), &app], self.limits.install, turn)?
            .map(|(_, took)| took))
    }

    /// `simctl launch --terminate-running-process <udid> <bundle id>`: the app's pid and how long the call took.
    pub(crate) fn launch(
        &self,
        udid: &Udid,
        bundle_id: &str,
        turn: Option<&Flight>,
    ) -> io::Result<Result<Launched, Refused>> {
        let args = [
            "launch",
            "--terminate-running-process",
            udid.as_str(),
            bundle_id,
        ];
        Ok(self
            .call(&args, self.limits.launch, turn)?
            .and_then(|(said, took)| {
                let pid = launched_pid(&said)
                    .ok_or_else(|| format!("simctl launch answered no pid: {}", said.trim()))?;
                Ok(Launched { pid, took })
            }))
    }

    /// Where the device holds `bundle_id`'s `.app`, `None` when it holds none (or is not a device of this set: the
    /// install that follows says which).
    pub(crate) fn container(
        &self,
        udid: &Udid,
        bundle_id: &str,
        turn: Option<&Flight>,
    ) -> io::Result<Option<String>> {
        let args = ["get_app_container", udid.as_str(), bundle_id, "app"];
        Ok(self
            .call(&args, self.limits.list, turn)?
            .ok()
            .map(|(path, _)| path.trim().to_string())
            .filter(|path| !path.is_empty()))
    }

    /// One `simctl [--set <set>] <args>`, stopped at `limit`: its stdout and how long it took when it exited 0, else
    /// why not. Its output goes to files, never a pipe: a pipe would need a reader per stream and would be held open
    /// by anything the call left running. `turn`, a lock the caller holds, is handed to the call (`Flight::pass_to`).
    fn call(
        &self,
        args: &[&str],
        limit: Duration,
        turn: Option<&Flight>,
    ) -> io::Result<Result<(String, Duration), Refused>> {
        let (mut out, mut err) = (capture()?, capture()?);
        let mut cmd = Command::new(&self.bin);
        if let Some(set) = &self.set {
            cmd.arg("--set").arg(set);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(err.try_clone()?);
        if let Some(turn) = turn {
            turn.pass_to(&mut cmd);
        }
        let verb = args.first().copied().unwrap_or_default();
        let t0 = Instant::now();
        // Through the build's slot, in its own process group: a stop signal to `build` reaches the call and what it
        // started as it reaches xcodebuild, the call starts with no signal blocked, and none starts once a stop has
        // begun. `run_packed` never runs a call beside xcodebuild, so the slot holds one at a time.
        let mut child = BUILD.spawn(&mut cmd)?;
        let waited = wait_within(&mut child, limit);
        BUILD.reaped();
        let Some(status) = waited? else {
            return Ok(Err(format!(
                "simctl {verb} did not answer in {} s and was stopped",
                limit.as_secs_f64()
            )));
        };
        let took = t0.elapsed();
        if status.success() {
            return Ok(Ok((read_back(&mut out)?, took)));
        }
        let said = read_back(&mut err)?;
        let said = said.trim();
        Ok(Err(match said.is_empty() {
            true => format!("simctl {verb} failed: {status}"),
            false => tail(said, STDERR_TAIL).to_string(),
        }))
    }
}

/// `child`'s exit, or `None` once `limit` passed and its process group was killed and the child waited for.
fn wait_within(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let t0 = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if t0.elapsed() >= limit {
            kill_group(child.id());
            let _ = child.wait();
            return Ok(None);
        }
        thread::sleep(POLL);
    }
}

/// The pid in `simctl launch`'s answer, `<bundle id>: <pid>`.
fn launched_pid(said: &str) -> Option<libc::pid_t> {
    let (_, pid) = said.trim().rsplit_once(": ")?;
    pid.parse().ok().filter(|pid| *pid > 0)
}

/// The last `max` bytes of `s`, from a character's start.
fn tail(s: &str, max: usize) -> &str {
    let mut from = s.len().saturating_sub(max);
    while !s.is_char_boundary(from) {
        from += 1;
    }
    &s[from..]
}

/// A file for one stream of a call, in the temp folder and removed from it at once: it lives until both ends close.
fn capture() -> io::Result<File> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let path = std::env::temp_dir().join(format!(
        "dv-simctl-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    fs::remove_file(&path)?;
    Ok(file)
}

/// What a call wrote to `file`, from its start, up to `OUTPUT_MAX`; bytes that are not UTF-8 are replaced.
fn read_back(file: &mut File) -> io::Result<String> {
    let mut bytes = Vec::new();
    file.rewind()?;
    file.take(OUTPUT_MAX).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests;
