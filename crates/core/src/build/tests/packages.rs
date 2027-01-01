//! Swift packages (`build/packages.rs`): pinned while the project carries `Package.resolved`, Xcode's to choose when it
//! carries none, and that build said and marked.

use super::super::packages::PINNED;
use super::*;

const RESOLVED: &str = "project.xcworkspace/xcshareddata/swiftpm/Package.resolved";

/// The options that pin the versions are in the call of a project with the file, and in no call of one without it.
#[tokio::test]
async fn versions_are_xcodes_to_choose_only_while_the_project_pins_none() {
    let r = Rig::new("packages").await;
    let env = r.env(true);
    let file = r.root.join("src/Sample/Sample.xcodeproj").join(RESOLVED);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let plan = format!("0 plant:{} built", file.display());
    let pins = |calls: Vec<String>| PINNED.map(|p| calls[0].contains(p));

    r.plan(&env, &[&plan]);
    let first = r.run(&env, &[]).await;
    assert!(first.ok && first.unpinned);
    assert_eq!(pins(r.calls(&env)), [false, false]);
    let log = fs::read_to_string(&first.log).unwrap();
    let said = format!("without Sample.xcodeproj/{RESOLVED}, so Xcode chose");
    assert_eq!(log.matches(&said).count(), 1, "{log}");

    // Xcode's own file stays in the checkout and pins nothing: the app may gain a package, for which Xcode writes another.
    r.plan(&env, &["0 now built"]);
    let second = r.run(&env, &[]).await;
    assert!(second.ok && !second.unpinned);
    assert_eq!(pins(r.calls(&env)), [false, false]);
    assert!(!fs::read_to_string(&second.log).unwrap().contains(&said));
    fs::remove_file(&file).unwrap();
    r.plan(&env, &[&plan]);
    assert!(r.run(&env, &[]).await.unpinned);

    // The app gained a package, so Xcode writes another in place of its own: said again, and its own from then on.
    let kept = PathBuf::from(format!("{}.packages", env.derived_data.display()));
    for own in [&file, &kept] {
        fs::write(own, "what Xcode wrote before").unwrap();
    }
    r.plan(&env, &[&plan]);
    let more = r.run(&env, &[]).await;
    assert!(more.ok && more.unpinned);
    assert_eq!(pins(r.calls(&env)), [false, false]);
    assert_eq!(fs::read(&kept).unwrap(), fs::read(&file).unwrap());

    // One that says anything else is the project's.
    fs::write(&file, "the project's own").unwrap();
    r.plan(&env, &["0 now built"]);
    let own = r.run(&env, &[]).await;
    assert!(own.ok && !own.unpinned);
    assert_eq!(pins(r.calls(&env)), [true, true]);
}

/// A project with no package from elsewhere gets no file from Xcode: no advice to commit one, and its app may be packed.
#[tokio::test]
async fn a_project_with_no_packages_is_told_nothing() {
    let r = Rig::new("no-packages").await;
    let env = r.env(true);
    fs::create_dir_all(r.root.join("src/Sample/Sample.xcodeproj")).unwrap();
    r.plan(&env, &["0 now built"]);
    let res = r.run(&env, &[]).await;
    assert!(res.ok && !res.unpinned);
    let kept = format!("{}.packages", env.derived_data.display());
    assert!(!Path::new(&kept).exists());
    assert!(!fs::read_to_string(&res.log)
        .unwrap()
        .contains("Package.resolved"));
}

/// A build refused for its envfile keeps that reason last in its log, where the answer takes it from.
#[tokio::test]
async fn the_advice_comes_before_a_refusal() {
    let mut r = Rig::new("packages-refused").await;
    r.cache.uid += 1;
    let env = r.env(true);
    let file = r.root.join("src/Sample/Sample.xcodeproj").join(RESOLVED);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let chosen = format!("65 plant:{} error: CAS error", file.display());
    let refused = format!("0 plant:{} rebuilt", r.envfile().display());
    r.plan(&env, &[&chosen, &refused]);
    let res = r.run(&env, &[]).await;
    assert!(!res.ok && res.unpinned);
    let log = fs::read_to_string(&res.log).unwrap();
    assert!(log.contains("so Xcode chose"), "{log}");
    assert!(
        log.lines().last().unwrap().contains("another user's"),
        "{log}"
    );
}
