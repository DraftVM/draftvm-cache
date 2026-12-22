//! The launch's watch at the real tool's 500 ms: the one place a test pays it, so production's watch stays tested
//! while every other test of a launch takes `PATIENT`'s one look.
use super::fake::{fake, Fake};
use crate::apppack::device::simctl::Limits;
use crate::apppack::device::Failed;
use std::fs;
use std::time::Duration;

#[test]
fn the_real_watch_is_half_a_second() {
    assert_eq!(Limits::REAL.launch_watch, Duration::from_millis(500));
}

/// A fake whose launches are watched as the real tool's, that has installed the product once: the next start only
/// relaunches it, so nothing runs between the launch's answer and the watch's first look.
fn watched(name: &str) -> Fake {
    let mut f = fake(name);
    f.devices.simctl.limits.launch_watch = Limits::REAL.launch_watch;
    f.start("p1", "/w/Shopper.app").unwrap();
    f
}

/// An app gone 0.05 s after its launch, a crash in its start, crashed: the watch runs ten times past it, so a loaded
/// host still sees it go, and with the watch skipped the one look comes before it, as nothing runs between the launch's
/// answer and the look.
#[test]
fn an_app_gone_within_the_real_watch_crashed() {
    let f = watched("device-watch-crash");
    fs::write(f.dir.join("launch"), "dies-soon").unwrap();
    let got = f.start("p1", "/w/Shopper.app");
    assert!(
        matches!(
            got,
            Err(Failed::Crashed {
                installed: None,
                ..
            })
        ),
        "{got:?}"
    );
}

/// An app that crashes 5 s after its launch, ten times the watch (or once its test ends), started: the watch ends,
/// never waits for the app.
#[test]
fn an_app_gone_after_the_real_watch_started() {
    let f = watched("device-watch-late");
    fs::write(f.dir.join("launch"), "dies-late").unwrap();
    let started = f.start("p1", "/w/Shopper.app").unwrap();
    assert_eq!(started.installed, None);
}
