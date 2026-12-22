//! The sweep's bound, and what it leaves alone.

use super::*;
use crate::tests::scratch;

fn apps(name: &str) -> std::path::PathBuf {
    let apps = scratch(name).join("apps");
    fs::create_dir_all(apps.join("locks")).unwrap();
    fs::create_dir_all(apps.join("devices")).unwrap();
    apps
}

/// One build looks at no more than `SWEEP_MAX` entries; the next builds take the rest.
#[test]
fn a_sweep_is_bounded_and_the_next_takes_the_rest() {
    let apps = apps("bp-sweep-bound");
    for n in 0..300 {
        fs::write(apps.join(format!("locks/{n:04}.lock")), "").unwrap();
    }
    assert_eq!(sweep(&apps), 256);
    assert_eq!(sweep(&apps), 44);
    assert_eq!(sweep(&apps), 0);
}

/// A device record, a staging folder outside `devices/`, a file of no known kind, and a staging file (not a folder)
/// of a free device: only the last goes.
#[test]
fn a_sweep_takes_only_what_a_killed_build_leaves() {
    let apps = apps("bp-sweep-kinds");
    let udid = "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE";
    fs::write(apps.join(format!("devices/{udid}")), "{}").unwrap();
    fs::create_dir_all(apps.join("locks/k.staging")).unwrap();
    fs::write(apps.join("devices/notes"), "").unwrap();
    fs::write(apps.join(format!("devices/{udid}.staging")), "").unwrap();
    assert_eq!(sweep(&apps), 1);
    assert!(apps.join(format!("devices/{udid}")).is_file());
    assert!(apps.join("locks/k.staging").is_dir());
    assert!(apps.join("devices/notes").is_file());
    assert!(!apps.join(format!("devices/{udid}.staging")).exists());
}

/// The sweep looks at every entry and counts what it removes, so device records (one per device a Mac ever used: every
/// session's device is a new one) never keep it from a staging folder a killed hit left, a bundle of hundreds of MB.
#[test]
fn device_records_never_starve_the_sweep_of_what_killed_builds_left() {
    // The control: behind 100 records the sweep reaches the staging folder; behind 600 it must too.
    for records in [100u32, 600] {
        let apps = crate::tests::scratch(&format!("h7-sweep-starve-{records}"));
        fs::create_dir_all(apps.join("locks")).unwrap();
        fs::create_dir_all(apps.join("devices")).unwrap();
        for n in 0..records {
            let udid = format!("{n:08X}-0000-4000-8000-000000000000");
            fs::write(apps.join(format!("devices/{udid}")), "{}").unwrap();
        }
        let half = apps.join("devices/FFFFFFFF-0000-4000-8000-000000000000.staging/Shopper.app");
        fs::create_dir_all(&half).unwrap();
        fs::write(half.join("Shopper"), vec![0u8; 1 << 16]).unwrap();
        for _ in 0..5 {
            sweep(&apps);
        }
        assert!(
            !half.exists(),
            "5 builds' sweeps never reached the staging folder a killed hit left behind {records} device records"
        );
    }
}

/// A device's record unused for `DEVICE_AGE` is taken for a gone device and removed, under the device's lock; one used
/// since (a hit marks it) stays, and so does one whose device a build holds.
#[test]
fn a_device_record_unused_for_long_is_removed_and_a_used_one_stays() {
    let apps = apps("bp-sweep-age");
    let (old, used) = (
        "00000001-0000-4000-8000-000000000000",
        "00000002-0000-4000-8000-000000000000",
    );
    for udid in [old, used] {
        fs::write(apps.join(format!("devices/{udid}")), "{}").unwrap();
    }
    // As old as the records, with no kind either, but not a device's: it stays.
    fs::write(apps.join("locks/notes"), "").unwrap();
    let later = SystemTime::now() + DEVICE_AGE + Duration::from_secs(60);
    let file = fs::File::options()
        .write(true)
        .open(apps.join(format!("devices/{used}")))
        .unwrap();
    file.set_modified(later).unwrap();
    let held = flight::lock(&apps.join(format!("devices/{old}.lock")), Duration::ZERO)
        .unwrap()
        .expect("the lock");
    assert_eq!(sweep_at(&apps, later), 0, "the device's lock is held");
    drop(held);
    assert_eq!(sweep_at(&apps, later), 1);
    assert!(!apps.join(format!("devices/{old}")).exists());
    assert!(apps.join(format!("devices/{used}")).exists());
    assert!(apps.join("locks/notes").exists());
    assert_eq!(sweep_at(&apps, SystemTime::now()), 0);
}

/// The count is what killed builds left, whatever order the folder lists it in (APFS and ext4 differ): a device's
/// lock file listed after its temp file or staging folder was already removed with them, under the turn that took
/// them, and is still one thing removed (Linux counted 3 of 4, 2026-11-17).
#[test]
fn the_count_does_not_depend_on_the_order_the_folder_lists_its_entries_in() {
    let apps = apps("bp-sweep-order");
    for n in 0..32u32 {
        let udid = format!(
            "{:08X}-0000-4000-8000-000000000000",
            n.wrapping_mul(0x9E37_79B9)
        );
        fs::write(apps.join(format!("devices/{udid}.lock")), "").unwrap();
        fs::write(apps.join(format!("devices/{udid}.tmp")), "{").unwrap();
        fs::create_dir_all(apps.join(format!("devices/{udid}.staging/Shopper.app"))).unwrap();
    }
    assert_eq!(sweep(&apps), 96);
    assert_eq!(fs::read_dir(apps.join("devices")).unwrap().count(), 0);
    assert_eq!(sweep(&apps), 0);
}
