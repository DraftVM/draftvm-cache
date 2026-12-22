//! `simctl`'s calls against the fake of `device/tests.rs`.
use super::*;
use crate::apppack::device::tests::{fake, LISTING, PATIENT, UDID};

mod record;

#[test]
fn a_device_id_is_five_groups_of_hex_and_nothing_else() {
    let udid: Udid = UDID.parse().unwrap();
    assert_eq!(udid.as_str(), UDID);
    let lower: Udid = UDID.to_lowercase().parse().unwrap();
    assert_eq!(
        lower, udid,
        "one device, one record, however the id was typed"
    );
    for no in [
        "",
        "booted",
        "2661BE54-DC11-4F52-A9AB-1C0BC767A4A",
        "2661BE54-DC11-4F52-A9AB-1C0BC767A4AEE",
        "2661BE54-DC11-4F52-A9AB-1C0BC767A4AG",
        "2661BE54DC11-4F52-A9AB-1C0BC767-A4AE",
        "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE-",
        "../../../etc/passwd/aaaa-bbbb-cccccccccccc",
        "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE\n",
    ] {
        assert!(no.parse::<Udid>().is_err(), "{no:?}");
    }
}

#[test]
fn a_device_is_found_in_the_listing_with_its_type_and_runtime() {
    let f = fake("simctl-listing");
    let simctl = &f.devices.simctl;
    let phone = simctl.device(&f.udid()).unwrap().expect("listed");
    assert_eq!(
        phone,
        Device {
            device_type: "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro".into(),
            runtime: "com.apple.CoreSimulator.SimRuntime.iOS-27-0".into(),
            booted: true,
        }
    );
    assert_eq!(phone.ios(), Some(Version([27, 0, 0])));
    let pad = simctl
        .device(&"66ab0754-587c-4fef-9a9b-0ea6f651748d".parse().unwrap())
        .unwrap()
        .expect("listed");
    assert_eq!(
        pad.device_type,
        "com.apple.CoreSimulator.SimDeviceType.iPad-Air-11-inch-M3"
    );
    assert!(!pad.booted);
    assert_eq!(pad.ios(), Some(Version([26, 5, 0])));
    let stranger = "00000000-0000-0000-0000-000000000000".parse().unwrap();
    assert_eq!(simctl.device(&stranger).unwrap(), None);
}

#[test]
fn a_runtime_of_another_platform_has_no_ios_version() {
    let on = |runtime: &str| {
        Device {
            device_type: String::new(),
            runtime: runtime.into(),
            booted: true,
        }
        .ios()
    };
    assert_eq!(
        on("com.apple.CoreSimulator.SimRuntime.iOS-18-3-1"),
        Some(Version([18, 3, 1]))
    );
    assert_eq!(on("com.apple.CoreSimulator.SimRuntime.tvOS-27-0"), None);
    assert_eq!(on("com.apple.CoreSimulator.SimRuntime.iOS-"), None);
    assert_eq!(on("iOS-27-0"), None);
}

/// A listing that cannot be read is an error, never "no such device": the caller must not take a dead
/// CoreSimulatorService for a device that is gone.
#[test]
fn a_listing_that_fails_or_does_not_parse_is_an_error() {
    let f = fake("simctl-bad-listing");
    fs::write(f.dir.join("listing"), "{\"devices\": [").unwrap();
    let e = f.devices.simctl.device(&f.udid()).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    assert!(e.to_string().starts_with("simctl list devices -j: "), "{e}");
    fs::write(
        f.dir.join("listing"),
        LISTING.replace("\"state\" : \"Booted\",", ""),
    )
    .unwrap();
    assert!(
        f.devices.simctl.device(&f.udid()).is_err(),
        "an entry without its state"
    );
    crate::tests::script(
        &f.dir.join("simctl"),
        "#!/bin/sh\necho 'CoreSimulatorService connection became invalid' >&2\nexit 1\n",
    );
    let e = f.devices.simctl.device(&f.udid()).unwrap_err();
    assert_eq!(
        e.to_string(),
        "simctl list devices: CoreSimulatorService connection became invalid"
    );
}

/// The set comes first, as `simctl --set <dir> <verb>` takes it, and each verb's arguments are the real tool's.
#[test]
fn each_call_is_the_real_tools_command_line() {
    let mut f = fake("simctl-argv");
    let udid = f.udid();
    let argv =
        |f: &crate::apppack::device::tests::Fake| fs::read_to_string(f.dir.join("calls")).unwrap();
    f.devices.simctl.device(&udid).unwrap();
    f.devices
        .simctl
        .install(&udid, Path::new("/w/Shopper.app"), None)
        .unwrap()
        .unwrap();
    f.devices
        .simctl
        .container(&udid, "dev.draftvm.Shopper", None)
        .unwrap()
        .unwrap();
    f.devices
        .simctl
        .launch(&udid, "dev.draftvm.Shopper", None)
        .unwrap()
        .unwrap();
    assert_eq!(
        argv(&f),
        format!(
            "list devices -j\ninstall {UDID} /w/Shopper.app\nget_app_container {UDID} dev.draftvm.Shopper app\n\
             launch --terminate-running-process {UDID} dev.draftvm.Shopper\n"
        )
    );
    fs::write(f.dir.join("calls"), "").unwrap();
    f.devices.simctl.set = Some(PathBuf::from("/sets/run-1"));
    f.devices.simctl.device(&udid).unwrap();
    f.devices
        .simctl
        .container(&udid, "dev.draftvm.Shopper", None)
        .unwrap();
    assert_eq!(
        argv(&f),
        format!("--set /sets/run-1 list devices -j\n--set /sets/run-1 get_app_container {UDID} dev.draftvm.Shopper app\n")
    );
}

#[test]
fn an_install_and_a_launch_answer_their_time_and_the_pid() {
    let f = fake("simctl-times");
    let t0 = Instant::now();
    let took = f
        .devices
        .simctl
        .install(&f.udid(), Path::new("/w/Shopper.app"), None)
        .unwrap()
        .unwrap();
    let launched = f
        .devices
        .simctl
        .launch(&f.udid(), "dev.draftvm.Shopper", None)
        .unwrap()
        .unwrap();
    let wall = t0.elapsed();
    assert!(took > Duration::ZERO && launched.took > Duration::ZERO);
    assert!(
        took + launched.took <= wall,
        "{took:?} + {:?} within {wall:?}",
        launched.took
    );
    assert!(launched.pid > 0);
    assert_eq!(
        f.devices
            .simctl
            .container(&f.udid(), "dev.draftvm.Shopper", None)
            .unwrap(),
        Some(format!("{}/Containers/1/Shopper.app", f.dir.display()))
    );
}

/// A call that never answers is stopped at its limit, with what it started, and says so; the limit is 2 s, which the
/// fake's shell needs to start its child on a loaded host, against a child that sleeps 600 s, judged at 60 s.
#[test]
fn a_call_that_never_answers_is_stopped_at_its_limit() {
    let f = fake("simctl-hangs");
    fs::write(f.dir.join("hangs"), "").unwrap();
    let t0 = Instant::now();
    let got = f
        .devices
        .simctl
        .call(
            &["install", UDID, "/w/Shopper.app"],
            Duration::from_secs(2),
            None,
        )
        .unwrap();
    assert_eq!(
        got,
        Err("simctl install did not answer in 2 s and was stopped".into())
    );
    assert!(t0.elapsed() >= Duration::from_secs(2));
    assert!(t0.elapsed() < Duration::from_secs(60));
    // What the call had started goes with it: the fake's own `sleep`, a child of the shell that was killed. A host
    // so loaded that the shell was stopped before it started one has nothing left to look for.
    let Ok(hung) = fs::read_to_string(f.dir.join("hung")) else {
        return;
    };
    let hung: libc::pid_t = hung.trim().parse().unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    // SAFETY: kill(2) with signal 0 sends nothing; it only asks whether the process exists.
    while unsafe { libc::kill(hung, 0) } == 0 {
        assert!(
            Instant::now() < until,
            "the stopped call's child {hung} still runs"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_failed_call_answers_the_end_of_its_stderr_or_its_status() {
    let f = fake("simctl-fails");
    let script =
        |text: &str| crate::tests::script(&f.dir.join("simctl"), &format!("#!/bin/sh\n{text}\n"));
    let call = || {
        f.devices
            .simctl
            .call(&["install"], PATIENT.list, None)
            .unwrap()
    };
    script("echo out; echo 'first line' >&2; echo ' last line ' >&2; exit 3");
    assert_eq!(call(), Err("first line\n last line".into()));
    script("exit 3");
    let why = call().unwrap_err();
    assert!(
        why.starts_with("simctl install failed: ") && why.contains('3'),
        "{why}"
    );
    // 3,009 bytes, more than the tail's 2,000: its end, from a character's start. The cut falls inside an é (two
    // bytes each), so the tail starts one byte later.
    script("i=0; while [ $i -lt 1500 ]; do printf é >&2; i=$((i+1)); done; printf 'x the end' >&2; exit 1");
    let why = call().unwrap_err();
    assert_eq!(why.len(), 1999);
    assert!(
        why.ends_with("éx the end") && why.starts_with('é'),
        "{}",
        &why[..8]
    );
    // A call that exits 0 answers its stdout whole, stderr or not.
    script("echo warning >&2; printf 'a\\nb\\n'");
    assert_eq!(call().map(|(said, _)| said), Ok("a\nb\n".into()));
}

#[test]
fn a_launchs_answer_is_the_bundle_id_and_a_pid() {
    assert_eq!(launched_pid("dev.draftvm.Shopper: 4242\n"), Some(4242));
    assert_eq!(launched_pid("odd: name: 7"), Some(7));
    for no in [
        "",
        "4242",
        "dev.draftvm.Shopper: ",
        "dev.draftvm.Shopper: 0",
        "dev.draftvm.Shopper: -5",
        "a: b",
        "a:7",
    ] {
        assert_eq!(launched_pid(no), None, "{no:?}");
    }
}

#[test]
fn a_tail_is_the_last_bytes_from_a_characters_start() {
    assert_eq!(tail("abcdef", 4), "cdef");
    assert_eq!(tail("abc", 4), "abc");
    assert_eq!(tail("abc", 3), "abc");
    assert_eq!(tail("", 4), "");
    assert_eq!(
        tail("aéb", 2),
        "b",
        "one byte into é: from the next character"
    );
    assert_eq!(tail("aéb", 3), "éb");
}
