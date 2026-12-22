//! `start_hashed`'s `held`, from which a build's record reads: called once, after the install or when the device
//! holds the app already, and before the launch; never after a failed install or on a busy device.
use super::*;
use std::cell::RefCell;

/// Starts `product` from `app` on the fake's device, with how many `simctl` calls had been made each time `held` ran.
fn start_noting(
    f: &Fake,
    product: &str,
    app: &'static str,
) -> (Result<Started, Failed>, Vec<usize>) {
    let held_at = RefCell::new(Vec::new());
    let made = || fs::read_to_string(f.dir.join("calls")).map_or(0, |c| c.lines().count());
    let held = || held_at.borrow_mut().push(made());
    let started = f
        .devices
        .start_hashed(&f.udid(), Some(product), None, BUNDLE, &at(app), &held)
        .unwrap();
    (started, held_at.into_inner())
}

/// The place of `verb` among `calls`.
fn place(calls: &[String], verb: &str) -> usize {
    calls
        .iter()
        .position(|c| c == verb)
        .unwrap_or_else(|| panic!("no {verb} in {calls:?}"))
}

#[test]
fn held_comes_once_after_the_install_and_before_the_launch_and_never_without_the_app() {
    let f = fake("device-held-hook");
    let (started, held_at) = start_noting(&f, "p1", "/w/Shopper.app");
    assert!(started.is_ok());
    let calls = f.calls();
    assert_eq!(held_at.len(), 1, "{calls:?}");
    assert!(
        place(&calls, "install") < held_at[0] && held_at[0] <= place(&calls, "launch"),
        "held after {} of {calls:?}",
        held_at[0]
    );
    // The device holds p1: no install, and `held` once before the launch.
    let (started, held_at) = start_noting(&f, "p1", "/w/Shopper.app");
    assert_eq!(started.unwrap().installed, None);
    let calls = f.calls();
    assert_eq!(held_at.len(), 1, "{calls:?}");
    assert!(held_at[0] <= place(&calls, "launch"), "{calls:?}");
    // An install that fails: never held.
    fs::write(f.dir.join("install-fails"), "refused").unwrap();
    let (started, held_at) = start_noting(&f, "p2", "/w2/Shopper.app");
    assert!(matches!(started, Err(Failed::Install(_))));
    assert!(held_at.is_empty());
    fs::remove_file(f.dir.join("install-fails")).unwrap();
    // A busy device: never held.
    let lock = f.devices.dir.join(format!("{UDID}.lock"));
    let other = flight::lock(&lock, Duration::ZERO).unwrap().unwrap();
    let busy = f.devices.start_within(
        &f.udid(),
        (Some("p1"), None),
        BUNDLE,
        (&at("/w/Shopper.app"), &|| panic!("held on a busy device")),
        Duration::from_millis(60),
    );
    assert_eq!(busy.unwrap(), Err(Failed::Busy));
    drop(other);
}
