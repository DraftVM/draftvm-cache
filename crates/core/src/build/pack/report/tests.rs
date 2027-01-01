use super::*;
use std::time::Duration;

const NOW: u64 = 1_800_000_000_000;
const KEY: &str = "4f1c";

fn since(ago_ms: u64) -> Provenance {
    Provenance {
        lane: "b".into(),
        at_unix_ms: NOW - ago_ms,
    }
}

fn started(installed: Option<u64>, launched: u64) -> Started {
    Started {
        installed: installed.map(Duration::from_millis),
        launched: Duration::from_millis(launched),
        pid: 4711,
    }
}

fn built(why: Why, packed: Packed, device: Option<Result<Started, NotStarted>>) -> PackReport {
    PackReport::Built {
        why,
        key: KEY.into(),
        packed,
        device,
    }
}

fn json(report: &PackReport) -> String {
    serde_json::to_string(&report.to_link()).unwrap()
}

fn changed(names: &[&str], more: usize) -> Changed {
    Changed {
        names: names.iter().map(|n| n.to_string()).collect(),
        more,
    }
}

#[test]
fn a_hit_says_what_was_served_and_that_no_xcodebuild_ran() {
    let installed = PackReport::Served {
        key: KEY.into(),
        native: "n".into(),
        since: since(240_000),
        started: started(Some(912), 349),
        last_edit: Some(Duration::from_millis(14_490)),
    };
    assert_eq!(
        pack_line(&installed, NOW),
        "pack: hit, native inputs unchanged since lane b's build 4 min ago; installed 0.9 s, launched 0.3 s, no xcodebuild ran; a native change builds, about 14 s (this lane's last incremental build); --build always rebuilds"
    );
    assert_eq!(
        json(&installed),
        r#"{"status":"hit","key":"4f1c","installed":true,"installMs":912,"launchMs":349}"#
    );
    let held = PackReport::Served {
        key: KEY.into(),
        native: "n".into(),
        since: since(59_999),
        started: started(None, 251),
        last_edit: None,
    };
    assert_eq!(
        pack_line(&held, NOW),
        "pack: hit, native inputs unchanged since lane b's build 59 s ago; relaunched in 0.3 s, the app was already installed, no xcodebuild ran; a native change builds; --build always rebuilds"
    );
    assert_eq!(
        json(&held),
        r#"{"status":"hit","key":"4f1c","installed":false,"launchMs":251}"#,
        "installed says simctl install ran (hostproto.PackResult): not on a relaunch"
    );
}

#[test]
fn a_miss_says_why_what_became_of_the_product_and_what_is_on_the_device() {
    let inputs = Why::Missed(Miss::InputsChanged {
        changed: changed(&["pnpm-lock.yaml", "ios/Camera.mm"], 0),
        since: since(3_600_000),
    });
    let stored = built(inputs, Packed::Stored, Some(Ok(started(Some(1_050), 300))));
    assert_eq!(
        pack_line(&stored, NOW),
        "pack: miss, native inputs changed since lane b's build 1 h ago: pnpm-lock.yaml, ios/Camera.mm; built below and packed for the next run; installed 1.1 s, launched 0.3 s"
    );
    assert_eq!(
        json(&stored),
        r#"{"status":"miss","reason":"inputs_changed","key":"4f1c","changed":["pnpm-lock.yaml","ios/Camera.mm"],"installed":true,"installMs":1050,"launchMs":300}"#
    );
    let learned = Why::Missed(Miss::LearnedChanged {
        changed: changed(&["shared/Base.xcconfig"], 3),
        since: since(172_800_000),
    });
    let not = built(
        learned,
        Packed::Not("ios/Podfile changed after the build started".into()),
        Some(Err(NotStarted {
            why: "simctl install did not answer in 120 s and was stopped".into(),
            installed: None,
        })),
    );
    assert_eq!(
        pack_line(&not, NOW),
        "pack: miss, a file the build read outside the key changed since lane b's build 2 d ago: shared/Base.xcconfig and 3 more; built below, not packed: ios/Podfile changed after the build started; not started: simctl install did not answer in 120 s and was stopped"
    );
    assert_eq!(
        json(&not),
        r#"{"status":"miss","reason":"learned_changed","key":"4f1c","changed":["shared/Base.xcconfig"],"installed":false}"#
    );
    let first = built(Why::Missed(Miss::NoPack), Packed::Failed, None);
    assert_eq!(
        pack_line(&first, NOW),
        "pack: miss, no build of these native inputs is held; the build below did not pass, so nothing is packed"
    );
    assert_eq!(
        json(&first),
        r#"{"status":"miss","reason":"no_pack","key":"4f1c","installed":false}"#
    );
    let corrupt = Why::Missed(Miss::PackCorrupt {
        blob: "9a0b".into(),
        since: since(172_799_999),
    });
    let held = built(corrupt, Packed::Held, Some(Ok(started(None, 420))));
    assert_eq!(
        pack_line(&held, NOW),
        "pack: miss, the pack of lane b's build 47 h ago lost blob 9a0b and was deleted; built below; the pack another build stored first is kept; relaunched in 0.4 s, the app was already installed"
    );
    assert_eq!(
        json(&held),
        r#"{"status":"miss","reason":"pack_corrupt","key":"4f1c","installed":false,"launchMs":420}"#
    );
    // Installed, then the app crashed: the device holds the new product, and the JSON says the install ran.
    let fell = NotStarted {
        why: "the app crashed at launch (pid 77)".into(),
        installed: Some(Duration::from_millis(300)),
    };
    let crashed_build = built(Why::Missed(Miss::NoPack), Packed::Stored, Some(Err(fell)));
    assert_eq!(
        pack_line(&crashed_build, NOW),
        "pack: miss, no build of these native inputs is held; built below and packed for the next run; not started: the app crashed at launch (pid 77)"
    );
    assert_eq!(
        json(&crashed_build),
        r#"{"status":"miss","reason":"no_pack","key":"4f1c","installed":true,"installMs":300}"#
    );
    let crashed = Why::NotStarted {
        reason: "launch_crashed",
        said: "the app crashed at launch (pid 812)".into(),
    };
    let rebuilt = built(crashed, Packed::Stored, Some(Ok(started(Some(900), 300))));
    assert_eq!(
        pack_line(&rebuilt, NOW),
        "pack: miss, the held pack was not used: the app crashed at launch (pid 812); built below and packed for the next run; installed 0.9 s, launched 0.3 s"
    );
    assert_eq!(
        json(&rebuilt),
        r#"{"status":"miss","reason":"launch_crashed","key":"4f1c","installed":true,"installMs":900,"launchMs":300}"#
    );
}

#[test]
fn off_says_its_reason_and_that_the_build_ran_unpacked() {
    let none = PackReport::Built {
        why: Why::Off {
            reason: "no_device".into(),
            detail: "no --device was given".into(),
        },
        key: String::new(),
        packed: Packed::Unkeyed,
        device: None,
    };
    assert_eq!(
        pack_line(&none, NOW),
        "pack: off (no_device), no --device was given; built below, not packed"
    );
    assert_eq!(
        json(&none),
        r#"{"status":"off","reason":"no_device","key":"","installed":false}"#
    );
    let always = built(
        Why::Off {
            reason: "requested".into(),
            detail: "--build always".into(),
        },
        Packed::Stored,
        Some(Ok(started(Some(2_000), 300))),
    );
    assert_eq!(
        pack_line(&always, NOW),
        "pack: off (requested), --build always; built below and packed for the next run; installed 2.0 s, launched 0.3 s"
    );
    assert_eq!(
        json(&always),
        r#"{"status":"off","reason":"requested","key":"4f1c","installed":true,"installMs":2000,"launchMs":300}"#
    );
}

/// An age is the largest unit that leaves a whole number, each edge on both sides; a pack dated after now (a clock
/// set back) is 0 s old, never a wrapped number.
#[test]
fn an_age_is_whole_seconds_minutes_hours_then_days() {
    for (ms, said) in [
        (0, "0 s"),
        (999, "0 s"),
        (1_000, "1 s"),
        (59_999, "59 s"),
        (60_000, "1 min"),
        (3_599_999, "59 min"),
        (3_600_000, "1 h"),
        (172_799_999, "47 h"),
        (172_800_000, "2 d"),
        (864_000_000, "10 d"),
    ] {
        assert_eq!(age(ms), said, "{ms}");
    }
    let later = PackReport::Served {
        key: KEY.into(),
        native: "n".into(),
        since: Provenance {
            lane: "b".into(),
            at_unix_ms: NOW + 5_000,
        },
        started: started(None, 300),
        last_edit: None,
    };
    assert!(pack_line(&later, NOW).contains("build 0 s ago;"));
    assert_eq!(millis(Duration::MAX), i64::MAX);
}
