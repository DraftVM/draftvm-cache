//! Where the runner may set a restored file's time (`recover::checkout_of`): under the checkout the pack, the settings,
//! git or the container's folder names, never one that holds the home.

use super::restoring::{checkout, request_in, restored};
use super::*;
use crate::apppack::testrepo::{modified, Repo, HOUR};

/// Where the runner may set a restored file's time (`recover::checkout_of`): with the project in `ios/` and the header
/// in the checkout's `node_modules/`, the container's folder alone leaves the header outside, kept and named; the
/// checkout the pack's lookup found, the one the cached settings map, or git's top level each take it in; and none of
/// them that holds the home by its real path: `/` named by the settings or the pack, the home itself, a home kept in
/// git and named through a link, whose top level git gives by its real path, a checkout named through a link to the
/// home, one with the home inside it, and a project in the home itself, which leaves no checkout and every file named
/// (a home that is no absolute path is refused where `HOME` is read: `cli/args.rs`).
#[tokio::test]
async fn a_restored_file_is_touched_only_under_the_checkout_the_pack_the_settings_or_git_name() {
    for by in [
        "folder",
        "pack",
        "settings",
        "git",
        "root",
        "home",
        "home-link",
        "in-home",
        "pack-root",
        "link-to-home",
        "above-home",
    ] {
        let mut r = Rig::new(&format!("touch-root-{by}")).await;
        let ws = checkout(&format!("touch-root-{by}"));
        let ios = ws.join("ios");
        fs::create_dir_all(ios.join("Sample.xcodeproj")).unwrap();
        if by == "git" || by == "home-link" {
            Repo::at(ws.clone());
        }
        if by == "home-link" {
            let home = scratch(&format!("touch-root-{by}-home")).join("home");
            std::os::unix::fs::symlink(&ws, &home).unwrap();
            r.cache.home = home;
        }
        if by == "in-home" {
            r.cache.home = ws.clone();
        }
        if by == "settings" {
            r.cache.checkout = Some(ws.clone());
        }
        if by == "root" {
            r.cache.checkout = Some("/".into());
        }
        if by == "home" {
            r.cache.checkout = Some(r.cache.home.clone());
        }
        if by == "link-to-home" {
            let link = scratch(&format!("touch-root-{by}-link")).join("ws");
            std::os::unix::fs::symlink(&ws, &link).unwrap();
            (r.cache.home, r.cache.checkout) = (ws.clone(), Some(link));
        }
        if by == "above-home" {
            (r.cache.home, r.cache.checkout) = (ws.join("home"), Some(ws.clone()));
        }
        let env = r.env(true);
        let (header, ended) = restored(&env, &ws.join("node_modules/kit/Kit.h"));
        r.plan(&env, &["0 now done"]);
        let found = match by {
            "pack" => Some(ws.as_path()),
            "pack-root" => Some(Path::new("/")),
            _ => None,
        };
        let req = request_in(&r, if by == "in-home" { &ws } else { &ios });
        let res = run_holding(Path::new(FAKE), &req, &env, &r.cache, false, None, found)
            .await
            .unwrap();
        assert!(res.ok, "{by}");
        let log = fs::read_to_string(&res.log).unwrap();
        let left = match by {
            "folder" | "root" | "home" | "home-link" | "pack-root" | "link-to-home"
            | "above-home" => Some(format!(
                "was left as it was: each is outside the checkout {}",
                ios.display()
            )),
            "in-home" => Some("was left as it was: each is under no checkout".to_string()),
            _ => None,
        };
        let counts = res.restored.unwrap_or_else(|| panic!("{by}"));
        assert_eq!(counts.files, 1, "{by}");
        if let Some(left) = left {
            assert_eq!(modified(&header), ended - HOUR, "{by}");
            assert!(log.contains(&left), "{by}: {log}");
            assert_eq!(counts.left, 1, "{by}");
        } else {
            assert!(modified(&header) > ended, "{by}");
            assert!(!log.contains("was left as it was"), "{by}: {log}");
            assert_eq!(counts.left, 0, "{by}");
        }
    }
}
