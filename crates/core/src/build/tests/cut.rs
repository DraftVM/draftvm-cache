//! A build that was killed costs the next one its kept tree; one that failed, or was stopped and ended by itself, does
//! not.

use super::lift::Lift;
use super::*;
use crate::build::cut;
use std::path::{Path, PathBuf};
use std::process::Command;

fn ended(script: &str) -> std::io::Result<std::process::ExitStatus> {
    crate::one_spawn::status(Command::new("/bin/sh").args(["-c", script]))
}

#[test]
fn only_a_killed_build_costs_the_next_its_tree() {
    let r = scratch("cut");
    let tree = r.join("27B52");
    for (how, gone) in [
        ("exit 0", false),
        ("exit 65", false),
        ("kill -TERM $$", false),
        ("kill -KILL $$", true),
        ("kill -SEGV $$", true),
    ] {
        fs::create_dir_all(tree.join("Build/Products")).unwrap();
        cut::begin(&tree).unwrap().end(&ended(how));
        assert!(
            tree.join("Build/Products").exists(),
            "{how}: until the next"
        );
        assert_eq!(
            cut::clear(&tree, &locked(&tree)).unwrap().is_some(),
            gone,
            "{how}"
        );
        assert_eq!(tree.join("Build").exists(), !gone, "{how}");
        assert!(tree.exists(), "{how}: the folder itself stays");
        assert_eq!(
            cut::clear(&tree, &locked(&tree)).unwrap(),
            None,
            "{how}: once"
        );
    }
    // A runner killed with its xcodebuild, or a Mac that went down, ends nothing.
    fs::create_dir_all(tree.join("Build")).unwrap();
    let _killed = cut::begin(&tree).unwrap();
    assert!(cut::clear(&tree, &locked(&tree)).unwrap().is_some());
    assert!(tree.exists() && !tree.join("Build").exists());
    // A second xcodebuild of the same build, which passes, does not make good what the first left.
    cut::begin(&tree).unwrap().end(&ended("kill -KILL $$"));
    cut::begin(&tree).unwrap().end(&ended("exit 0"));
    assert!(cut::clear(&tree, &locked(&tree)).unwrap().is_some());
    // One that never started wrote nothing.
    cut::begin(&tree).unwrap().never_ran();
    assert_eq!(cut::clear(&tree, &locked(&tree)).unwrap(), None);
    fs::remove_dir_all(&r).unwrap();
}

/// A mark whose tree is gone (a delete got that far before a crash) ends in an empty tree, not an error.
#[test]
fn a_mark_without_its_tree_leaves_an_empty_one() {
    let r = scratch("cutgone");
    let _lift = Lift(r.clone());
    let tree = r.join("27B52");
    fs::create_dir_all(&tree).unwrap();
    let _killed = cut::begin(&tree).unwrap();
    fs::remove_dir_all(&tree).unwrap();
    assert!(cut::clear(&tree, &locked(&tree)).unwrap().is_some());
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 0);
}

/// Through the runner: an xcodebuild that ended, failed or not, leaves no mark, nor does one that could not start; one
/// that was killed leaves it.
#[tokio::test]
async fn a_build_that_ended_leaves_no_mark() {
    let r = Rig::new("cutmark").await;
    let env = r.cache.prepare("app", CacheWanted::On).await.unwrap();
    let mark = PathBuf::from(format!("{}.building", env.derived_data.display()));
    for plan in ["0 now done", "65 now error: no"] {
        r.plan(&env, &[plan]);
        let req = r.request(&[]);
        let build = run(Path::new(FAKE), &req, &env, &r.cache, false);
        build.await.unwrap();
        assert!(!mark.exists(), "{plan}");
    }
    let req = r.request(&[]);
    let none = run(
        Path::new("/nonexistent/xcodebuild"),
        &req,
        &env,
        &r.cache,
        false,
    );
    assert!(none.await.is_err());
    assert!(!mark.exists(), "never started");
    r.plan(&env, &["0 kill gone"]);
    let killed = run(Path::new(FAKE), &req, &env, &r.cache, false);
    assert!(!killed.await.unwrap().ok);
    assert!(mark.exists(), "killed");
}

/// An aside that is no folder and refuses its delete says why, not that it is no folder: the fallback to a folder's
/// delete keeps the unlink's refusal, so the line names it.
#[cfg(target_os = "macos")]
#[test]
fn a_refused_aside_names_its_own_refusal() {
    let r = scratch("cutasidewhy");
    let _lift = Lift(r.clone());
    let aside = r.join("27B52.cut-1");
    fs::write(&aside, "").unwrap();
    super::lift::flag(&aside, "uchg");
    let e = cut::remove_aside(&aside).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
}
