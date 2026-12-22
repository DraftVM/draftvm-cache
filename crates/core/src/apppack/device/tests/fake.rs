//! A fake `simctl`: a shell script that keeps one device's state in files beside it, answers with the real tool's
//! words where they were captured and logs every call.
use crate::apppack::device::simctl::{Limits, Simctl, Udid};
use crate::apppack::device::{Devices, Failed, Record, Started};
use crate::tests::scratch;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub(crate) const UDID: &str = "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE";
/// Limits no fake reaches on any host: a verdict never rests on how fast a shell script starts. The watch is one
/// look, since a fake app that crashes has already exited when its launch answers (`crashes`); of core's tests only
/// the watch's own pay the real 500 ms, and the binary's process tests run `Limits::REAL` itself.
pub(crate) const PATIENT: Limits = Limits {
    list: Duration::from_secs(3600),
    install: Duration::from_secs(3600),
    launch: Duration::from_secs(3600),
    slack: Duration::from_secs(3600),
    launch_watch: Duration::ZERO,
};
pub(super) const BUNDLE: &str = "dev.draftvm.Shopper";

/// The real listing's shape, two runtimes, with the keys the real tool writes and paths of no one's home.
pub(crate) const LISTING: &str = r#"{
  "devices" : {
    "com.apple.CoreSimulator.SimRuntime.iOS-27-0" : [
      {
        "dataPath" : "/Users/dev/Library/Developer/CoreSimulator/Devices/2661BE54-DC11-4F52-A9AB-1C0BC767A4AE/data",
        "dataPathSize" : 1840119808,
        "logPath" : "/Users/dev/Library/Logs/CoreSimulator/2661BE54-DC11-4F52-A9AB-1C0BC767A4AE",
        "udid" : "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE",
        "lastUsedAt" : "2026-10-30T22:16:36Z",
        "isAvailable" : true,
        "logPathSize" : 118784,
        "deviceTypeIdentifier" : "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro",
        "state" : "Booted",
        "name" : "slim-template"
      }
    ],
    "com.apple.CoreSimulator.SimRuntime.iOS-26-5" : [
      {
        "dataPath" : "/Users/dev/Library/Developer/CoreSimulator/Devices/66AB0754-587C-4FEF-9A9B-0EA6F651748D/data",
        "dataPathSize" : 18337792,
        "logPath" : "/Users/dev/Library/Logs/CoreSimulator/66AB0754-587C-4FEF-9A9B-0EA6F651748D",
        "udid" : "66AB0754-587C-4FEF-9A9B-0EA6F651748D",
        "isAvailable" : true,
        "deviceTypeIdentifier" : "com.apple.CoreSimulator.SimDeviceType.iPad-Air-11-inch-M3",
        "state" : "Shutdown",
        "name" : "iPad Air"
      }
    ]
  }
}
"#;

pub(super) const FAKE: &str = r#"#!/bin/sh
D=$(dirname "$0")
echo "$*" >> "$D/calls"
[ -e "$D/xcb-running" ] && echo "$*" >> "$D/overlaps"
[ "$1" = --set ] && shift 2
[ -e "$D/hangs" ] && { sleep 600 & echo $! > "$D/hung"; wait; }
verb=$1; shift
[ "$verb" = list ] && { cat "$D/listing"; exit 0; }
[ "$verb" = launch ] && shift
grep -qx "$1" "$D/udids" || { echo "Invalid device: $1" >&2; exit 148; }
case $verb in
install)
  [ -e "$D/install-fails" ] && { cat "$D/install-fails" >&2; exit 1; }
  n=$(($(cat "$D/installs") + 1)); echo "$n" > "$D/installs"
  echo "$2" > "$D/app"
  mkdir -p "$D/Containers/$n"
  old=$(cat "$D/container" 2>/dev/null); new="$D/Containers/$n/$(basename "$2")"
  # The bundle's bytes and times, as the real install copies them; a path that names no bundle, an empty one.
  { [ -d "$2" ] && cp -Rp "$2" "$D/Containers/$n/"; } || mkdir -p "$new"
  # Over an installed app the real install keeps its copy of a file whose size and whole-second modification time
  # equal the new one's (the night of 2026-11-15: two lanes' debug dylibs of one size written in one second).
  if [ -d "$old" ]; then (cd "$new" && find . -type f) | while read -r f; do
    if [ -f "$old/$f" ] && [ "$(wc -c < "$old/$f") $(date -r "$old/$f" +%s)" = "$(wc -c < "$new/$f") $(date -r "$new/$f" +%s)" ]; then
      cp -p "$old/$f" "$new/$f"
    fi
  done; fi
  echo "$new" > "$D/container";;
get_app_container)
  [ -s "$D/container" ] || { printf 'An error was encountered processing the command (domain=NSPOSIXErrorDomain, code=2):\nThe operation couldn\342\200\231t be completed. No such file or directory\nNo such file or directory\n' >&2; exit 2; }
  cat "$D/container";;
launch)
  case $(cat "$D/launch") in
  fails) printf 'An error was encountered processing the command (domain=FBSOpenApplicationServiceErrorDomain, code=1):\nSimulator device failed to launch %s.\n' "$2" >&2; exit 1;;
  crashes) sh -c 'exit 0' & pid=$!; wait $pid; echo "$2: $pid";;
  crashes-once) echo runs > "$D/launch"; sh -c 'exit 0' & pid=$!; wait $pid; echo "$2: $pid";;
  mute) echo launched;;
  dies-soon) (sleep 0.05) > /dev/null 2>&1 & echo "$2: $!";;
  dies-late) (n=0; while [ -e "$D/alive" ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n + 1)); done) > /dev/null 2>&1 &
     echo "$2: $!";;
  *) (n=0; while [ -e "$D/alive" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n + 1)); done) > /dev/null 2>&1 &
     echo "$2: $!";;
  esac;;
esac
"#;

/// A fake `simctl` with one device, `UDID`, and the folder its state and `apps/devices` live in.
pub(crate) struct Fake {
    pub dir: PathBuf,
    pub devices: Devices,
}

pub(crate) fn fake(name: &str) -> Fake {
    let dir = scratch(name);
    let bin = dir.join("simctl");
    crate::tests::script(&bin, FAKE);
    for (file, text) in [
        ("listing", LISTING),
        ("udids", UDID),
        ("installs", "0"),
        ("launch", "runs"),
    ] {
        fs::write(dir.join(file), format!("{text}\n")).unwrap();
    }
    fs::write(dir.join("calls"), "").unwrap();
    // The fake app runs while this file is there, at most 60 s: `Fake`'s drop removes it.
    fs::write(dir.join("alive"), "").unwrap();
    fs::create_dir_all(dir.join("apps/devices")).unwrap();
    let devices = Devices {
        simctl: Simctl {
            bin,
            set: None,
            limits: PATIENT,
        },
        dir: dir.join("apps/devices"),
    };
    Fake { dir, devices }
}

/// The test that made the fake is over: its fake app ends.
impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.join("alive"));
    }
}

impl Fake {
    pub fn udid(&self) -> Udid {
        UDID.parse().unwrap()
    }

    /// The verbs called since the last read, in order.
    pub fn calls(&self) -> Vec<String> {
        let said = fs::read_to_string(self.dir.join("calls")).unwrap();
        fs::write(self.dir.join("calls"), "").unwrap();
        said.lines()
            .map(|l| l.split(' ').next().unwrap().to_string())
            .collect()
    }

    pub(super) fn state(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(file))
            .unwrap()
            .trim()
            .to_string()
    }

    pub(super) fn start(&self, product: &str, app: &str) -> Result<Started, Failed> {
        self.devices
            .start(&self.udid(), Some(product), BUNDLE, &|_| Ok(app.into()))
            .unwrap()
    }

    pub(super) fn record(&self) -> Record {
        self.devices.record(&self.udid()).expect("a record")
    }
}
