//! A stop signal to `build` reaches a running `simctl` call as it reaches xcodebuild (`child::BUILD`), with what the
//! call started, and no call starts after it. A test binary of its own, so a process of its own: a stop is for good in
//! the process that takes it, and every other test of the crate spawns through the same slot.

use draftvm_cache_core::apppack::device::simctl::{Limits, Simctl, Udid};
use draftvm_cache_core::build::child::{Stopped, BUILD};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread;
use std::time::{Duration, Instant};

/// A `simctl` that never answers: a shell waiting on a child of its own, whose pid it writes beside itself.
const HANGS: &str = "#!/bin/sh\nsleep 600 &\necho $! > \"$(dirname \"$0\")/hung\"\nwait\n";

/// CoreSimulator's record of a booted iPhone 18 Pro on iOS 27.2, in its keys' shape.
#[cfg(target_os = "macos")]
fn booted_record(udid: &Udid) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>UDID</key>\n\t<string>{}</string>\n\
         \t<key>deviceType</key>\n\t<string>com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro</string>\n\t<key>isDeleted</key>\n\
         \t<false/>\n\t<key>runtime</key>\n\t<string>com.apple.CoreSimulator.SimRuntime.iOS-27-2</string>\n\t<key>state</key>\n\
         \t<integer>3</integer>\n</dict>\n</plist>\n",
        udid.as_str()
    )
}

#[test]
fn a_stop_ends_a_running_simctl_call_with_what_it_started_and_refuses_the_next() {
    let dir = std::env::temp_dir().join(format!("dv-simctl-stop-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("simctl");
    fs::write(&bin, HANGS).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let hour = Duration::from_secs(3600);
    let simctl = Simctl {
        bin,
        set: None,
        limits: Limits {
            list: hour,
            install: hour,
            launch: hour,
            slack: hour,
            launch_watch: Duration::ZERO,
        },
    };
    let udid: Udid = "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE".parse().unwrap();
    let call = {
        let (simctl, udid) = (simctl.clone(), udid.clone());
        thread::spawn(move || simctl.device(&udid))
    };
    // The call runs, and has started its child, before the stop: waited for, bounded generously.
    let until = Instant::now() + Duration::from_secs(60);
    let hung = loop {
        if let Ok(pid) = fs::read_to_string(dir.join("hung")) {
            if let Ok(pid) = pid.trim().parse::<libc::pid_t>() {
                break pid;
            }
        }
        assert!(Instant::now() < until, "the fake never started its child");
        thread::sleep(Duration::from_millis(10));
    };
    let stopped = BUILD.stop(libc::SIGTERM, Duration::from_secs(5));
    assert!(
        matches!(stopped, Stopped::Exited(_) | Stopped::Killed),
        "{stopped:?}"
    );
    let answered = call.join().unwrap().unwrap_err().to_string();
    assert!(answered.starts_with("simctl list devices: "), "{answered}");
    // What the call started is gone with it.
    let until = Instant::now() + Duration::from_secs(60);
    // SAFETY: kill(2) with signal 0 sends nothing; it only asks whether the process exists.
    while unsafe { libc::kill(hung, 0) } == 0 {
        assert!(Instant::now() < until, "the call's child {hung} still runs");
        thread::sleep(Duration::from_millis(10));
    }
    let refused = simctl.device(&udid).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::Interrupted, "{refused}");
    assert_eq!(refused.to_string(), "the build was stopped by signal 15");
    // Nor is a booted device's own record read after the stop (PlistBuddy is no `simctl` call, so `BUILD` does not
    // refuse it): the listing, refused, answers.
    #[cfg(target_os = "macos")]
    {
        let set = dir.join("set");
        fs::create_dir_all(set.join(udid.as_str())).unwrap();
        fs::write(
            set.join(udid.as_str()).join("device.plist"),
            booted_record(&udid),
        )
        .unwrap();
        let in_set = Simctl {
            set: Some(set),
            ..simctl.clone()
        };
        let refused = in_set.device(&udid).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::Interrupted, "{refused}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
