//! A device read from CoreSimulator's own record of it, `<set>/<udid>/device.plist`, instead of the listing.
use super::*;

/// PlistBuddy's lines for a device's record, in `RECORD_KEYS`' order: a booted device of this id is the answer, and
/// anything else is none, for the listing to give.
#[test]
fn a_record_answers_only_for_a_booted_device_of_its_id() {
    let udid: Udid = UDID.parse().unwrap();
    let lines = |id: &str, state: &str, deleted: &str, runtime: &str, kind: &str| {
        format!("{id}\n{state}\n{deleted}\n{runtime}\n{kind}\n")
    };
    let (runtime, kind) = (
        "com.apple.CoreSimulator.SimRuntime.iOS-27-2",
        "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro",
    );
    assert_eq!(
        booted(&lines(UDID, "3", "false", runtime, kind), &udid),
        Some(Device {
            device_type: kind.into(),
            runtime: runtime.into(),
            booted: true,
        })
    );
    let lower = UDID.to_lowercase();
    assert!(booted(&lines(&lower, "3", "false", runtime, kind), &udid).is_some());
    for (why, printed) in [
        ("shut down", lines(UDID, "1", "false", runtime, kind)),
        ("booting", lines(UDID, "2", "false", runtime, kind)),
        ("deleted", lines(UDID, "3", "true", runtime, kind)),
        (
            "another device",
            lines(
                "00000000-0000-0000-0000-000000000000",
                "3",
                "false",
                runtime,
                kind,
            ),
        ),
        ("no runtime", lines(UDID, "3", "false", "", kind)),
        ("no type", lines(UDID, "3", "false", runtime, "")),
        ("a key missing", format!("{UDID}\n3\nfalse\n{runtime}\n")),
        (
            "a line more",
            format!("{}x\n", lines(UDID, "3", "false", runtime, kind)),
        ),
    ] {
        assert_eq!(booted(&printed, &udid), None, "{why}");
    }
}

/// What CoreSimulator writes for a device, in `state`.
#[cfg(target_os = "macos")]
fn device_plist(state: u8) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>UDID</key>\n\
         \t<string>{UDID}</string>\n\t<key>deviceType</key>\n\t<string>com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro</string>\n\
         \t<key>isDeleted</key>\n\t<false/>\n\t<key>isEphemeral</key>\n\t<false/>\n\t<key>lastUsedAt</key>\n\
         \t<date>2026-11-22T01:17:10Z</date>\n\t<key>name</key>\n\t<string>item20</string>\n\t<key>runtime</key>\n\
         \t<string>com.apple.CoreSimulator.SimRuntime.iOS-27-2</string>\n\t<key>runtimePolicy</key>\n\
         \t<string>System</string>\n\t<key>state</key>\n\t<integer>{state}</integer>\n</dict>\n</plist>\n"
    )
}

/// A booted device is read from CoreSimulator's record of it by PlistBuddy, and `simctl list` (80 to 90 ms of every
/// build) does not run; a record that says another state is the listing's to answer.
#[cfg(target_os = "macos")]
#[test]
fn a_booted_device_is_read_from_its_record_without_the_listing() {
    let f = fake("simctl-record");
    let set = f.dir.join("set");
    fs::create_dir_all(set.join(UDID)).unwrap();
    let simctl = Simctl {
        set: Some(set.clone()),
        ..f.devices.simctl.clone()
    };
    fs::write(set.join(UDID).join("device.plist"), device_plist(3)).unwrap();
    let phone = simctl.device(&f.udid()).unwrap().expect("its record");
    assert_eq!(
        (
            phone.device_type.as_str(),
            phone.runtime.as_str(),
            phone.booted
        ),
        (
            "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro",
            "com.apple.CoreSimulator.SimRuntime.iOS-27-2",
            true
        )
    );
    assert_eq!(f.calls().len(), 0, "the listing ran");
    fs::write(set.join(UDID).join("device.plist"), device_plist(1)).unwrap();
    let listed = simctl.device(&f.udid()).unwrap().expect("listed");
    assert_eq!(
        listed.runtime,
        "com.apple.CoreSimulator.SimRuntime.iOS-27-0"
    );
    assert_eq!(f.calls().len(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn a_record_still_saying_booted_is_believed_over_a_listing_that_says_shut_down() {
    let f = fake("simctl-stale-record");
    fs::write(
        f.dir.join("listing"),
        LISTING.replace("\"state\" : \"Booted\"", "\"state\" : \"Shutdown\""),
    )
    .unwrap();
    let set = f.dir.join("set");
    fs::create_dir_all(set.join(UDID)).unwrap();
    fs::write(set.join(UDID).join("device.plist"), device_plist(3)).unwrap();
    let simctl = Simctl {
        set: Some(set),
        ..f.devices.simctl.clone()
    };
    assert!(
        simctl
            .device(&f.udid())
            .unwrap()
            .expect("its record")
            .booted
    );
    assert_eq!(f.calls().len(), 0, "the listing ran");
}
