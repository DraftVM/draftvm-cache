//! What `start` installs from, and what makes a record worth trusting beyond the container's path.
use super::*;
use std::cell::Cell;
use std::os::unix::fs::PermissionsExt;

/// A pack's bundle is made only when the device needs an install, in the device's own staging folder, under its
/// lock, and the folder is gone once the install ended.
#[test]
fn a_bundle_is_made_only_for_an_install_and_its_folder_is_gone_after() {
    let f = fake("device-staged");
    let made = Cell::new(0);
    let bundle = |into: &Path| {
        made.set(made.get() + 1);
        let app = into.join("Shopper.app");
        fs::create_dir_all(&app)?;
        Ok(app)
    };
    let staging = f.devices.dir.join(format!("{UDID}.staging"));
    // What a build killed mid-install left behind is cleared before the next bundle is made.
    fs::create_dir_all(staging.join("Shopper.app/old")).unwrap();
    let first = f.devices.start(&f.udid(), Some("p1"), BUNDLE, &bundle);
    assert!(first.unwrap().unwrap().installed.is_some());
    assert_eq!(made.get(), 1);
    assert_eq!(
        f.state("app"),
        staging.join("Shopper.app").display().to_string()
    );
    assert!(!staging.exists());
    let again = f.devices.start(&f.udid(), Some("p1"), BUNDLE, &bundle);
    assert_eq!(again.unwrap().unwrap().installed, None);
    assert_eq!(made.get(), 1, "the device held it: no bundle was made");
}

/// A bundle that cannot be made (a pack's blob the reaper took) is a failed install, the caller's to build over,
/// and `simctl install` is never run.
#[test]
fn a_bundle_that_cannot_be_made_is_a_failed_install() {
    let f = fake("device-no-bundle");
    let got = f.devices.start(&f.udid(), Some("p1"), BUNDLE, &|_| {
        Err(io::Error::other("blob 12ab is gone"))
    });
    assert_eq!(
        got.unwrap(),
        Err(Failed::Install(
            "the app's bundle could not be made: blob 12ab is gone".into()
        ))
    );
    assert!(f.calls().is_empty());
    assert!(!f.devices.dir.join(format!("{UDID}.staging")).exists());
}

/// A product whose files could not land in the store has no product id: it is installed every time, and the record of what the device
/// held before it goes, since the device no longer holds that.
#[test]
fn a_product_with_no_id_is_always_installed_and_leaves_no_record() {
    let f = fake("device-no-id");
    f.start("p1", "/w/Shopper.app").unwrap();
    for _ in 0..2 {
        let got = f
            .devices
            .start(&f.udid(), None, BUNDLE, &at("/w/Shopper.app"));
        assert!(got.unwrap().unwrap().installed.is_some());
        assert_eq!(f.devices.record(&f.udid()), None);
    }
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.state("installs"), "4");
}

/// The record does not rest on the container's path alone: an install by another hand that lands at the same path
/// is another folder, and the product is installed again.
#[test]
fn a_container_replaced_at_the_same_path_is_not_trusted() {
    let f = fake("device-same-path");
    f.start("p1", "/w/Shopper.app").unwrap();
    let container = PathBuf::from(f.state("container"));
    // Moved aside, so the old folder keeps its inode and the new one cannot get it.
    fs::rename(&container, f.dir.join("aside")).unwrap();
    fs::create_dir_all(&container).unwrap();
    f.calls();
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    // Another folder is no install of ours, whatever the device names: it is not asked.
    assert_eq!(f.calls(), ["install", "launch", "get_app_container"]);
    // A container that is no folder on this Mac says nothing either way: installed, and no record kept.
    fs::write(f.dir.join("container"), "/nowhere/Shopper.app\n").unwrap();
    let script = FAKE.replace("  echo \"$new\" > \"$D/container\";;", ";;");
    assert_ne!(script, FAKE);
    fs::write(f.dir.join("simctl"), script).unwrap();
    assert!(f.start("p1", "/w/Shopper.app").unwrap().installed.is_some());
    assert_eq!(f.devices.record(&f.udid()), None);
}

/// A turn outlasts an install and a launch that both run to their limits: the real tool's is 200 s.
#[test]
fn a_turn_on_a_device_is_both_limits_and_the_slack() {
    assert_eq!(turn(simctl::Limits::REAL), Duration::from_secs(200));
    let odd = simctl::Limits {
        list: Duration::from_secs(1000),
        install: Duration::from_secs(7),
        launch: Duration::from_secs(40),
        slack: Duration::from_secs(3),
        launch_watch: Duration::from_secs(2),
    };
    assert_eq!(turn(odd), Duration::from_secs(50));
}

/// The record's view of an installed app moves with what an edit does (a file's bytes rewritten in place, a file
/// written new and renamed over it, a file added or removed, a link retargeted) and not with what no edit of the app
/// does: a mode changed, an extended attribute set, the folder read.
#[test]
fn the_contents_of_an_installed_app_move_with_an_edit_and_not_with_its_mode() {
    let top = crate::tests::scratch("device-contents");
    let app = top.join("Shopper.app");
    fs::create_dir_all(app.join("Frameworks")).unwrap();
    fs::write(app.join("Shopper"), "binary").unwrap();
    std::os::unix::fs::symlink("Shopper", app.join("Frameworks/link")).unwrap();
    let first = contents(&app).unwrap();
    assert_eq!(contents(&app).unwrap(), first);
    fs::set_permissions(app.join("Shopper"), fs::Permissions::from_mode(0o700)).unwrap();
    xattr_set(&app.join("Shopper"));
    assert_eq!(
        contents(&app).unwrap(),
        first,
        "a mode or an attribute is no edit"
    );
    let edits: [&dyn Fn(); 4] = [
        &|| {
            let f = fs::OpenOptions::new()
                .write(true)
                .open(app.join("Shopper"))
                .unwrap();
            f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
                .unwrap();
        },
        &|| {
            fs::write(top.join("new"), "binary").unwrap();
            let at = fs::metadata(app.join("Shopper"))
                .unwrap()
                .modified()
                .unwrap();
            fs::File::options()
                .write(true)
                .open(top.join("new"))
                .unwrap()
                .set_modified(at)
                .unwrap();
            fs::rename(top.join("new"), app.join("Shopper")).unwrap();
        },
        &|| fs::write(app.join("Added"), "x").unwrap(),
        &|| {
            fs::remove_file(app.join("Frameworks/link")).unwrap();
            std::os::unix::fs::symlink("Added", app.join("Frameworks/link")).unwrap();
        },
    ];
    let mut seen = vec![first];
    for (n, edit) in edits.iter().enumerate() {
        edit();
        let now = contents(&app).unwrap();
        assert!(!seen.contains(&now), "edit {n} not seen");
        seen.push(now);
    }
}

/// Sets an extended attribute on `path`, as Finder or a quarantine would.
fn xattr_set(path: &Path) {
    let status = crate::one_spawn::status(
        std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "dev.draftvm.test", "1"])
            .arg(path),
    );
    // Off macOS there is no xattr tool: the mode case stands alone.
    if let Ok(status) = status {
        assert!(status.success());
    }
}

/// By hand: `DRAFTVM_TIME_CONTENTS=<an .app> cargo test time_the_contents_of_an_app -- --nocapture` prints what the
/// record's view and a hash of every byte cost on that app, the median of seven. Does nothing without the variable.
#[test]
fn time_the_contents_of_an_app() {
    let Some(app) = std::env::var_os("DRAFTVM_TIME_CONTENTS") else {
        return;
    };
    let app = std::path::PathBuf::from(app);
    let median = |f: &dyn Fn()| {
        let mut ms: Vec<f64> = (0..7)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        ms[3]
    };
    let stat = median(&|| drop(contents(&app).unwrap()));
    let bytes = median(&|| {
        let mut folders = vec![app.clone()];
        while let Some(folder) = folders.pop() {
            for e in fs::read_dir(folder).unwrap() {
                let p = e.unwrap().path();
                let m = fs::symlink_metadata(&p).unwrap();
                if m.is_dir() {
                    folders.push(p);
                } else if m.is_file() {
                    crate::apppack::store::hash_file(&p).unwrap();
                }
            }
        }
    });
    println!("contents (stat walk): {stat:.2} ms; every byte hashed: {bytes:.2} ms");
}
