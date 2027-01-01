//! The lane's module cache: made, marked used, its lane's stale folders of other Xcode builds pruned, emptied for a
//! rebuild, and a folder that cannot be made costing the build its default only.

use super::*;
use crate::buildcache::CacheWanted;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

fn lane(root: &Path) -> BuildCache {
    BuildCache {
        root: root.to_path_buf(),
        lane: "dv-p01".into(),
        home: "/Users/dv-p01".into(),
        uid: crate::tests::uid(),
        developer_dir: "/Dev".into(),
        socket: root.join("none.sock"),
        xcode_build: "27B52".into(),
        envfile: Some(root.join("envfile").into()),
        checkout: None,
    }
}

/// `path`, a folder made if missing, last modified `age` ago.
fn aged(path: &Path, age: Duration) {
    if !path.exists() {
        fs::create_dir_all(path).unwrap();
    }
    let then = SystemTime::now() - age;
    fs::File::open(path).unwrap().set_modified(then).unwrap();
}

/// Every path under `dir`, sorted, no link followed.
fn under(dir: &Path) -> Vec<PathBuf> {
    let mut all = vec![];
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if fs::symlink_metadata(&p).unwrap().is_dir() {
            all.extend(under(&p));
        }
        all.push(p);
    }
    all.sort();
    all
}

/// A build marks its own folder used and keeps a folder of another Xcode build used within `STALE_AFTER`; one unused
/// for longer goes, with what it holds; a file beside them is not a folder of an Xcode build and stays, and a link to
/// a stale folder elsewhere stays with that folder.
#[tokio::test]
async fn prepare_marks_its_folder_used_and_prunes_the_lanes_stale_xcode_builds() {
    let root = crate::tests::scratch("modules-prune");
    let c = lane(&root);
    let lane_dir = root.join("modules/dv-p01");
    let day = Duration::from_secs(24 * 60 * 60);
    fs::create_dir_all(lane_dir.join("27A99")).unwrap();
    fs::write(lane_dir.join("27A99/ctx.pcm"), b"pcm").unwrap();
    fs::write(lane_dir.join("notes.txt"), b"").unwrap();
    aged(&lane_dir.join("27B52"), 30 * day);
    aged(&lane_dir.join("27A99"), 15 * day);
    aged(&lane_dir.join("27C10"), 13 * day);
    aged(&lane_dir.join("notes.txt"), 30 * day);
    let linked = root.join("elsewhere/27A50");
    fs::create_dir_all(&linked).unwrap();
    fs::write(linked.join("ctx.pcm"), b"pcm").unwrap();
    aged(&linked, 30 * day);
    std::os::unix::fs::symlink(&linked, lane_dir.join("27A50")).unwrap();
    let env = c.prepare("app", CacheWanted::Off).await.unwrap();
    assert!(env.notes.is_empty(), "{:?}", env.notes);
    let mut left: Vec<_> = fs::read_dir(&lane_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["27A50", "27B52", "27C10", "notes.txt"]);
    assert!(
        linked.join("ctx.pcm").exists(),
        "the link's folder keeps what it holds"
    );
    let used = fs::metadata(lane_dir.join("27B52"))
        .unwrap()
        .modified()
        .unwrap();
    assert!(
        SystemTime::now().duration_since(used).unwrap() < day,
        "marked used now"
    );
}

/// A default only removes work, so a folder that cannot be made (here `modules` is a file) costs the build that default,
/// cached or not: no `MODULE_CACHE_DIR` reaches xcodebuild, which uses Xcode's own, and one note says why.
#[tokio::test]
async fn a_module_cache_that_cannot_be_made_drops_the_row_never_the_build() {
    let root = crate::tests::scratch("modules-unmade");
    fs::write(root.join("modules"), b"not a folder").unwrap();
    let c = lane(&root);
    for wanted in [CacheWanted::On, CacheWanted::Off] {
        let env = c.prepare("app", wanted).await.unwrap();
        assert!(
            !env.settings.iter().any(|(k, _)| k == MODULE_CACHE),
            "{wanted:?}: {:?}",
            env.settings
        );
        assert_eq!(env.notes.len(), 1, "{wanted:?}: {:?}", env.notes);
        assert!(
            env.notes[0].starts_with(&format!(
                "the lane's module cache {} could not be made (",
                c.module_cache().display()
            )) && env.notes[0].ends_with("): this build uses Xcode's own, in its kept tree"),
            "{}",
            env.notes[0]
        );
    }
}

/// The recovery's emptying: what the folder held goes, and the folder is there again, the lane's, for the rebuild.
#[test]
fn emptying_the_module_cache_leaves_it_empty_and_the_lanes() {
    let root = crate::tests::scratch("modules-empty");
    let c = lane(&root);
    let dir = c.module_cache();
    fs::create_dir_all(dir.join("ctx")).unwrap();
    fs::write(dir.join("ctx/Foundation.pcm"), b"pcm").unwrap();
    c.empty_module_cache().unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    fs::remove_dir_all(&dir).unwrap();
    c.empty_module_cache().unwrap();
    assert!(dir.is_dir(), "a folder already gone is made");
}

/// A folder of another Xcode build last marked exactly `STALE_AFTER` ago stays; one a second older goes.
#[test]
fn a_folder_goes_only_once_it_is_older_than_stale_after() {
    let root = crate::tests::scratch("modules-boundary");
    let c = lane(&root);
    let dir = c.module_cache();
    fs::create_dir_all(&dir).unwrap();
    let other = dir.with_file_name("27A99");
    fs::create_dir_all(&other).unwrap();
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::File::open(&other).unwrap().set_modified(then).unwrap();
    assert!(prune_others(&dir, then + STALE_AFTER).is_empty());
    assert!(other.is_dir(), "exactly STALE_AFTER old stays");
    assert!(prune_others(&dir, then + STALE_AFTER + Duration::from_secs(1)).is_empty());
    assert!(!other.exists(), "a second older goes");
}

/// A stale folder that will not go is a line, and the prune goes on past it: two that will not go are two lines and the
/// one that can go goes, in whatever order the listing gives them.
#[test]
fn a_folder_that_will_not_go_is_a_line_and_the_next_still_goes() {
    let root = crate::tests::scratch("modules-locked");
    let c = lane(&root);
    let dir = c.module_cache();
    fs::create_dir_all(&dir).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    let locked = [dir.with_file_name("27A00"), dir.with_file_name("27C10")];
    for l in &locked {
        fs::create_dir_all(l.join("ctx")).unwrap();
        fs::write(l.join("ctx/F.pcm"), b"pcm").unwrap();
        fs::set_permissions(l.join("ctx"), fs::Permissions::from_mode(0o500)).unwrap();
        aged(l, 30 * day);
    }
    aged(&dir.with_file_name("27A99"), 30 * day);
    let mut notes = prune_others(&dir, SystemTime::now());
    for l in &locked {
        fs::set_permissions(l.join("ctx"), fs::Permissions::from_mode(0o700)).unwrap();
    }
    notes.sort();
    assert_eq!(notes.len(), 2, "{notes:?}");
    for (note, l) in notes.iter().zip(&locked) {
        assert!(
            note.starts_with(&format!(
                "the lane's module caches of other Xcode builds were not pruned: {}: ",
                l.display()
            )),
            "{note}"
        );
    }
    assert!(
        !dir.with_file_name("27A99").exists(),
        "the one that can go goes"
    );
}

/// Never through a link: with a lane folder, or `modules/`, a link to a folder elsewhere, `prepare` drops the row and
/// says why, the recovery's emptying is an error, and nothing under that folder is made or deleted.
#[tokio::test]
async fn the_prune_never_follows_a_link_at_the_lane_or_at_modules() {
    let day = Duration::from_secs(24 * 60 * 60);
    for (name, link_at) in [
        ("modules-link-lane", "modules/dv-p01"),
        ("modules-link-root", "modules"),
    ] {
        let root = crate::tests::scratch(name);
        let elsewhere = root.join("elsewhere");
        let lane_there = if link_at == "modules" {
            elsewhere.join("dv-p01")
        } else {
            elsewhere.clone()
        };
        aged(&lane_there.join("27A99"), 30 * day);
        let at = root.join(link_at);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
        let c = lane(&root);
        let before = under(&elsewhere);
        let env = c.prepare("app", CacheWanted::Off).await.unwrap();
        assert_eq!(
            under(&elsewhere),
            before,
            "{link_at}: made or deleted there"
        );
        assert!(
            !env.settings.iter().any(|(k, _)| k == MODULE_CACHE),
            "{link_at}: {:?}",
            env.settings
        );
        assert_eq!(env.notes.len(), 1, "{link_at}: {:?}", env.notes);
        assert!(
            env.notes[0].contains(" is not a folder of its own): "),
            "{}",
            env.notes[0]
        );
        fs::create_dir_all(lane_there.join("27B52")).unwrap();
        fs::write(lane_there.join("27B52/ctx.pcm"), b"pcm").unwrap();
        let before = under(&elsewhere);
        assert!(c.empty_module_cache().is_err(), "{link_at}");
        assert_eq!(under(&elsewhere), before, "{link_at}: emptied there");
    }
}

/// A folder stale in the listing that another Xcode build's `prepare` marks used before its turn stays: `prune_one`
/// reads it again just before the delete, never deciding from the listing.
#[test]
fn a_folder_marked_used_after_the_listing_stays() {
    let root = crate::tests::scratch("modules-marked");
    let other = lane(&root).module_cache().with_file_name("27A99");
    aged(&other, 30 * Duration::from_secs(24 * 60 * 60));
    let now = SystemTime::now();
    assert!(stale(&other, now), "stale as listed");
    aged(&other, Duration::ZERO);
    prune_one(&other, now).unwrap();
    assert!(other.is_dir(), "marked after the listing, it stays");
}

/// A stale folder already gone when its delete runs, another `prepare` having deleted it since the read, is nothing to
/// say.
#[test]
fn a_stale_folder_already_gone_is_nothing_to_say() {
    let gone = crate::tests::scratch("modules-gone").join("27A99");
    remove_dir_if_present(&gone).unwrap();
}

/// The recovery's emptying says when the folder will not go, never pretending it emptied it.
#[test]
fn emptying_a_module_cache_that_will_not_go_is_its_error() {
    let root = crate::tests::scratch("modules-empty-locked");
    let c = lane(&root);
    let dir = c.module_cache();
    fs::create_dir_all(dir.join("ctx")).unwrap();
    fs::write(dir.join("ctx/F.pcm"), b"pcm").unwrap();
    fs::set_permissions(dir.join("ctx"), fs::Permissions::from_mode(0o500)).unwrap();
    let r = c.empty_module_cache();
    fs::set_permissions(dir.join("ctx"), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}

/// Prepares of two Xcode builds of one lane at once, a third Xcode build's folder stale: it goes, and the prepares that
/// delete it together say nothing. This proves the concurrent delete only; the read again before it is
/// `a_folder_marked_used_after_the_listing_stays`'s.
#[test]
fn prepares_at_once_prune_the_stale_folder_and_say_nothing() {
    let root = crate::tests::scratch("modules-at-once");
    let lane_dir = root.join("modules/dv-p01");
    let day = Duration::from_secs(24 * 60 * 60);
    for _ in 0..50 {
        let stale = lane_dir.join("27A99");
        fs::create_dir_all(stale.join("ctx")).unwrap();
        fs::write(stale.join("ctx/F.pcm"), b"pcm").unwrap();
        aged(&stale.join("ctx"), 30 * day);
        aged(&stale, 30 * day);
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let c = BuildCache {
                    xcode_build: if i % 2 == 0 { "27B52" } else { "27C10" }.into(),
                    ..lane(&root)
                };
                std::thread::spawn(move || {
                    let mut env = c.env("app", None);
                    c.keep_module_cache(&mut env);
                    env.notes
                })
            })
            .collect();
        for t in threads {
            let notes = t.join().unwrap();
            assert!(notes.is_empty(), "{notes:?}");
        }
        assert!(!lane_dir.join("27A99").exists());
    }
}
