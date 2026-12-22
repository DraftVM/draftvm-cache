//! The hit path against the fake `simctl` of `tests/fake.rs`.
mod before_launch;
mod fake;
mod held;
mod stamp;
mod watch;

use super::*;
pub(crate) use fake::{fake, Fake, LISTING, PATIENT, UDID};
use fake::{BUNDLE, FAKE};
use std::os::unix::fs::MetadataExt;

/// A bundle that is already a folder: a build's own product.
fn at(app: &'static str) -> impl Fn(&Path) -> io::Result<PathBuf> {
    move |_| Ok(app.into())
}

#[test]
fn a_product_is_installed_recorded_and_launched() {
    let f = fake("device-first");
    let started = f.start("p1", "/w/Shopper.app").unwrap();
    assert!(started.installed.is_some());
    assert!(started.pid > 0);
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    assert_eq!(f.state("app"), "/w/Shopper.app");
    assert_eq!(
        f.record(),
        Record {
            product: "p1".into(),
            bundle_id: BUNDLE.into(),
            container: format!("{}/Containers/1/Shopper.app", f.dir.display()),
            folder: fs::metadata(f.dir.join("Containers/1/Shopper.app"))
                .unwrap()
                .ino(),
            contents: contents(&f.dir.join("Containers/1/Shopper.app")).unwrap(),
        }
    );
    // The lock and the record's temp file are gone; the record is the folder's one file.
    let left: Vec<_> = fs::read_dir(&f.devices.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, [UDID]);
    // The launched process is the one named: it is alive after the watch.
    assert!(!exited_within(started.pid, Duration::ZERO));
}

/// The hit path's skip: a device that holds the product is asked for its container and relaunched, nothing else.
#[test]
fn a_device_that_holds_the_product_is_only_relaunched() {
    let f = fake("device-held");
    f.start("p1", "/w/Shopper.app").unwrap();
    f.calls();
    let again = f.start("p1", "/w/Shopper.app").unwrap();
    assert_eq!(again.installed, None);
    assert_eq!(f.calls(), ["get_app_container", "launch"]);
    assert_eq!(f.state("installs"), "1");
    // Another product, or the same product under another bundle id, is installed over it.
    assert!(f
        .start("p2", "/w2/Shopper.app")
        .unwrap()
        .installed
        .is_some());
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    assert_eq!(f.record().product, "p2");
    let other_id = f
        .devices
        .start(&f.udid(), Some("p2"), "dev.draftvm.Other", &|_| {
            Ok("/w2/Shopper.app".into())
        });
    assert!(other_id.unwrap().unwrap().installed.is_some());
    assert_eq!(f.state("installs"), "3");
}

/// Spec decision 4: the device is the truth. An erased device names no container, an install by another hand names
/// another one, a record that does not parse says nothing: each is installed again.
#[test]
fn a_record_the_device_does_not_confirm_is_not_trusted() {
    let f = fake("device-truth");
    f.start("p1", "/w/Shopper.app").unwrap();
    fs::write(f.dir.join("container"), "").unwrap(); // erased
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.state("installs"), "2");
    fs::create_dir_all(f.dir.join("elsewhere/Shopper.app")).unwrap();
    fs::write(
        f.dir.join("container"),
        format!("{}/elsewhere/Shopper.app\n", f.dir.display()),
    )
    .unwrap(); // installed by another hand
    f.calls();
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(
        f.calls(),
        [
            "get_app_container",
            "install",
            "launch",
            "get_app_container"
        ]
    );
    fs::write(f.devices.dir.join(UDID), b"{\"product\":").unwrap(); // cut
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    fs::remove_file(f.devices.dir.join(UDID)).unwrap(); // lost
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.state("installs"), "5");
    assert!(
        f.start("p1", "/w/Shopper.app").unwrap().installed.is_none(),
        "and trusted again once it holds"
    );
}

/// What an install leaves to do (its container asked, the folder read, the record written, the staging copy cleared)
/// runs inside the launch's watch, not before the launch; the record is the same.
#[test]
fn an_install_is_recorded_inside_the_launch_s_watch() {
    let f = fake("device-record-in-watch");
    f.start("p1", "/w/Shopper.app").unwrap();
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    assert_eq!(f.record().product, "p1");
    assert!(!f.devices.dir.join(format!("{UDID}.staging")).exists());
}

/// A record whose container folder is gone (an uninstall, or another install, which the real tool gives a new folder)
/// is installed over without asking the device: no answer of its could make that folder ours. Another folder at the
/// path is the same.
#[test]
fn a_record_whose_container_is_gone_is_installed_without_asking_the_device() {
    let f = fake("device-gone");
    f.start("p1", "/w/Shopper.app").unwrap();
    fs::remove_dir_all(f.dir.join("Containers/1/Shopper.app")).unwrap();
    fs::write(f.dir.join("container"), "").unwrap();
    f.calls();
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    let held = f.dir.join("Containers/2/Shopper.app");
    fs::rename(&held, f.dir.join("moved")).unwrap();
    fs::create_dir(&held).unwrap();
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    assert_eq!(f.state("installs"), "3");
}

/// An install whose container cannot be read after it claims nothing.
#[test]
fn an_install_the_device_does_not_show_leaves_no_record() {
    let f = fake("device-unshown");
    f.start("p1", "/w/Shopper.app").unwrap();
    // The fake's install now writes its container where `get_app_container` does not look.
    let script = FAKE.replace(
        "> \"$D/container\";;",
        "> \"$D/container-unseen\"; : > \"$D/container\";;",
    );
    assert_ne!(script, FAKE);
    fs::write(f.dir.join("simctl"), script).unwrap();
    assert!(f
        .start("p2", "/w2/Shopper.app")
        .unwrap()
        .installed
        .is_some());
    assert_eq!(f.devices.record(&f.udid()), None);
}

/// The record still says what the device holds.
#[test]
fn a_failed_install_is_the_agents_to_read_and_nothing_is_launched() {
    let f = fake("device-install-fails");
    f.start("p1", "/w/Shopper.app").unwrap();
    f.calls();
    let why = "An error was encountered processing the command (domain=com.apple.CoreSimulator.SimError, code=405):\nUnable to lookup in current state: Shutdown";
    fs::write(f.dir.join("install-fails"), why).unwrap();
    assert_eq!(
        f.start("p2", "/w2/Shopper.app"),
        Err(Failed::Install(why.into()))
    );
    assert_eq!(f.calls(), ["install"]);
    assert_eq!(f.record().product, "p1");
    fs::remove_file(f.dir.join("install-fails")).unwrap();
    assert_eq!(
        f.start("p1", "/w/Shopper.app").unwrap().installed,
        None,
        "p1 is still what the device holds"
    );
}

#[test]
fn an_app_that_dies_at_launch_is_reported_crashed() {
    let f = fake("device-crash");
    fs::write(f.dir.join("launch"), "crashes").unwrap();
    let Err(Failed::Crashed { pid, installed }) = f.start("p1", "/w/Shopper.app") else {
        panic!("a crash");
    };
    assert!(pid > 0);
    assert!(installed.is_some(), "the install before the launch ran");
    assert_eq!(
        f.record().product,
        "p1",
        "it is installed; it does not stay up"
    );
}

#[test]
fn a_launch_simctl_refuses_is_the_agents_to_read() {
    let f = fake("device-launch-fails");
    fs::write(f.dir.join("launch"), "fails").unwrap();
    let Err(Failed::Launch { why, installed }) = f.start("p1", "/w/Shopper.app") else {
        panic!("a refused launch");
    };
    assert!(
        why.ends_with("Simulator device failed to launch dev.draftvm.Shopper."),
        "{why}"
    );
    assert!(installed.is_some());
    fs::write(f.dir.join("launch"), "mute").unwrap();
    assert_eq!(
        f.start("p1", "/w/Shopper.app"),
        Err(Failed::Launch {
            why: "simctl launch answered no pid: launched".into(),
            installed: None,
        }),
        "the device holds the product: nothing installed before the launch"
    );
}

/// A device another build holds is waited for, bounded, and nothing reaches it meanwhile.
#[test]
fn a_device_another_build_holds_is_busy_after_the_wait() {
    let f = fake("device-busy");
    let lock = f.devices.dir.join(format!("{UDID}.lock"));
    let other = flight::lock(&lock, Duration::ZERO).unwrap().unwrap();
    let wait = Duration::from_millis(60);
    let busy = f.devices.start_within(
        &f.udid(),
        (Some("p1"), None),
        BUNDLE,
        (&at("/w/Shopper.app"), &|| {}),
        wait,
    );
    assert_eq!(busy.unwrap(), Err(Failed::Busy));
    assert!(f.calls().is_empty());
    drop(other);
    assert!(f.start("p1", "/w/Shopper.app").is_ok());
}

/// Two builds onto one device at once: whichever goes last, the record names the product whose install made the
/// container the device now names.
#[test]
fn two_builds_onto_one_device_take_turns() {
    let f = fake("device-turns");
    let turns: Vec<_> = ["p1", "p2", "p3", "p4"]
        .into_iter()
        .map(|product| {
            let (devices, udid) = (f.devices.clone(), f.udid());
            thread::spawn(move || {
                let app = format!("/w/{product}/Shopper.app");
                devices
                    .start(&udid, Some(product), BUNDLE, &|_| Ok(app.clone().into()))
                    .unwrap()
                    .unwrap()
            })
        })
        .collect();
    for turn in turns {
        assert!(turn.join().unwrap().installed.is_some());
    }
    let record = f.record();
    assert_eq!(record.container, f.state("container"));
    assert_eq!(f.state("app"), format!("/w/{}/Shopper.app", record.product));
    // Each turn was whole: no call of one build between another's install and launch.
    let calls = f.calls();
    assert_eq!(calls.len(), 12);
    for turn in calls.chunks(3) {
        assert_eq!(turn, ["install", "launch", "get_app_container"]);
    }
}

#[test]
fn a_device_unknown_to_the_set_fails_the_install_with_simctls_words() {
    let f = fake("device-unknown");
    let stranger: Udid = "00000000-0000-0000-0000-000000000000".parse().unwrap();
    let got = f
        .devices
        .start(&stranger, Some("p1"), BUNDLE, &at("/w/Shopper.app"))
        .unwrap();
    assert_eq!(
        got,
        Err(Failed::Install(
            "Invalid device: 00000000-0000-0000-0000-000000000000".into()
        ))
    );
}

/// Infrastructure, not a result: no `simctl` to run, or no folder for the record.
#[test]
fn a_simctl_that_cannot_run_is_an_error() {
    let mut f = fake("device-missing");
    f.devices.simctl.bin = f.dir.join("none");
    let got = f
        .devices
        .start(&f.udid(), Some("p1"), BUNDLE, &at("/w/Shopper.app"));
    assert_eq!(got.unwrap_err().kind(), io::ErrorKind::NotFound);
    let mut f = fake("device-no-folder");
    f.devices.dir = f.dir.join("none");
    assert!(f
        .devices
        .start(&f.udid(), Some("p1"), BUNDLE, &at("/w/Shopper.app"))
        .is_err());
}

#[test]
fn a_process_is_watched_until_it_is_gone_or_the_watch_ends() {
    let mut child =
        crate::one_spawn::spawn(std::process::Command::new("/bin/sh").args(["-c", "exit 0"]))
            .unwrap();
    let pid = child.id() as libc::pid_t;
    child.wait().unwrap();
    assert!(
        exited_within(pid, Duration::ZERO),
        "reaped: gone at the first look"
    );
    let me = std::process::id() as libc::pid_t;
    let t0 = Instant::now();
    assert!(!exited_within(me, Duration::from_millis(50)));
    assert!(
        t0.elapsed() >= Duration::from_millis(50),
        "watched the whole watch"
    );
    // Pid 1 is another user's (or ours as root): it answers EPERM or 0, alive either way.
    assert!(!exited_within(1, Duration::ZERO));
    // A process that ends during the watch is seen before the watch does.
    let mut brief =
        crate::one_spawn::spawn(std::process::Command::new("/bin/sh").args(["-c", "sleep 0.1"]))
            .unwrap();
    let pid = brief.id() as libc::pid_t;
    let reaper = thread::spawn(move || brief.wait().unwrap());
    let t0 = Instant::now();
    assert!(exited_within(pid, Duration::from_secs(60)));
    assert!(t0.elapsed() < Duration::from_secs(30));
    reaper.join().unwrap();
}

/// No test leaves its fake app behind: the process `launch` started ends once the fake is dropped, at the end of the
/// test, judged at 30 s against a fake app that would otherwise run 60.
#[test]
fn the_fake_app_ends_with_its_test() {
    let pid = {
        let f = fake("device-app-ends");
        let started = f.start("p1", "/w/Shopper.app").unwrap();
        // SAFETY: kill(2) with signal 0 sends nothing; it only asks whether the process exists.
        let alive = unsafe { libc::kill(started.pid, 0) };
        assert_eq!(alive, 0, "alive while the test runs");
        started.pid
    };
    let until = std::time::Instant::now() + Duration::from_secs(30);
    // SAFETY: as above.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            std::time::Instant::now() < until,
            "the fake app {pid} outlived its test"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
