//! `--name value`, anywhere in the arguments.

use std::path::PathBuf;

/// The value after the first `name` in `a`; None when `name` is absent or last.
pub fn value(a: &[String], name: &str) -> Option<String> {
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .cloned()
}

/// The lane: `--lane`'s value, else `$USER`, refused unless it is one plain segment (`check_lane`), before any path is
/// built from it. `$USER` is read here, for both verbs; `lane_from` decides.
pub(super) fn lane(given: Option<String>) -> Result<String, String> {
    lane_from(given, std::env::var("USER").ok())
}

fn lane_from(given: Option<String>, user: Option<String>) -> Result<String, String> {
    let lane = match given.or(user) {
        Some(l) => l,
        None => return Err("USER is unset: pass --lane".to_string()),
    };
    crate::buildcache::check_lane(&lane)?;
    Ok(lane)
}

/// The build user's home: `$HOME`, refused unless it is an absolute path, since the runner's checkout guard compares
/// real paths against it (`build/recover.rs`' `checkout_of`) and the prefix maps name it, and refused when its map
/// cannot carry it (`mappable`): such a map would be split or expanded in every cached build's settings, which then
/// misses or fails. `home_from` decides.
pub(super) fn home() -> Result<PathBuf, String> {
    home_from(std::env::var_os("HOME").map(PathBuf::from))
}

fn home_from(home: Option<PathBuf>) -> Result<PathBuf, String> {
    match home {
        None => Err("HOME is unset".to_string()),
        Some(h) if !h.is_absolute() => Err(format!(
            "HOME is no absolute path: {:?}",
            h.display().to_string()
        )),
        Some(h) => mappable("HOME", h),
    }
}

/// The cache root, `--root`'s or the default under the home: refused, as the home is, when its prefix maps
/// (`<root>/spm/<lane>=/^spm` and the build folder's `<root>/derived/<lane>/<app>/<xcode build>/SourcePackages=/^packages`)
/// cannot carry it. Both verbs build their `BuildCache` through this.
pub(super) fn root(root: PathBuf) -> Result<PathBuf, String> {
    mappable(
        "the cache root (--root, else .draftvm/cache under HOME)",
        root,
    )
}

/// `path` when the prefix map written from its real path can carry it, else the refusal, naming `what` it is.
fn mappable(what: &str, path: PathBuf) -> Result<PathBuf, String> {
    match crate::buildcache::unmappable_path(&path) {
        Some((c, real)) => Err(format!(
            "{what} holds {c:?}, which a prefix map cannot carry: {:?}",
            real.display().to_string()
        )),
        None => Ok(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The home is `$HOME` when it is an absolute path; unset, empty or relative it is refused, by name, before any
    /// guard compares against it.
    #[test]
    fn the_home_is_an_absolute_home_or_refused() {
        assert_eq!(
            home_from(Some("/Users/a".into())),
            Ok(PathBuf::from("/Users/a"))
        );
        assert_eq!(home_from(None).unwrap_err(), "HOME is unset");
        for bad in ["", "home", "./a"] {
            let why = home_from(Some(bad.into())).unwrap_err();
            assert!(why.starts_with("HOME is no absolute path: "), "{why}");
        }
    }

    /// A home a prefix map cannot carry is refused by name, read as the maps write it, its real path: `build_env`
    /// puts `<home>=/^home` into a setting Xcode splits at whitespace and Swift at the first `=`, as it does the
    /// checkout's (`checkout_map`, which leaves such a checkout unmapped; a home has no build without its map). A
    /// home of plain characters passes, and so does a link named with a space to such a folder, whose name no map
    /// writes. The cache root is refused the same way, by its own name.
    #[test]
    fn a_home_or_a_cache_root_a_prefix_map_cannot_carry_is_refused() {
        for bad in [
            "/Users/a b",
            "/Users/a\tb",
            "/Users/a=b",
            "/Users/$(X)",
            "/Users/a\"b",
            "/Users/a'b",
            "/Users/a\\b",
        ] {
            let why = home_from(Some(bad.into())).unwrap_err();
            let named = why.starts_with("HOME holds ")
                && why.contains(", which a prefix map cannot carry: ");
            assert!(named, "{bad:?}: {why}");
        }
        let top = crate::tests::scratch("home-map");
        let (real, link) = (top.join("a b"), top.join("home"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let why = home_from(Some(link.clone())).unwrap_err();
        assert!(why.starts_with("HOME holds ' ', "), "{why}");
        assert!(why.ends_with("/a b\""), "the real path is named: {why}");
        let plain = top.join("a-b_c.d+e@f");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(home_from(Some(plain.clone())), Ok(plain.clone()));
        let spaced = top.join("my home");
        std::os::unix::fs::symlink(&plain, &spaced).unwrap();
        assert_eq!(home_from(Some(spaced.clone())), Ok(spaced.clone()));
        // A root not made yet is read by its real folder: under the link named with a space it is the plain folder's.
        assert_eq!(root(plain.join("cache")), Ok(plain.join("cache")));
        let default = spaced.join(".draftvm/cache");
        assert_eq!(root(default.clone()), Ok(default));
        let why = root(link.join(".draftvm/cache")).unwrap_err();
        let named = why
            .starts_with("the cache root (--root, else .draftvm/cache under HOME) holds ' ', ")
            && why.ends_with("/a b/.draftvm/cache\"");
        assert!(named, "{why}");
        // A relative root is read from the working folder, whose own path decides a plain one, and answered as given.
        let here = std::env::current_dir().unwrap();
        let here_ok = crate::buildcache::unmappable_path(&here).is_none();
        let given = here_ok.then(|| PathBuf::from("rel/cache"));
        assert_eq!(root("rel/cache".into()).ok(), given, "{here:?}");
        let why = root("rel cache".into()).unwrap_err();
        assert!(why.ends_with("/rel cache\""), "{why}");
        // A `..` after a folder not made yet is read as given.
        let why = root(top.join("missing/../a b")).unwrap_err();
        assert!(why.ends_with("/missing/../a b\""), "{why}");
    }

    /// The lane is `--lane`'s when given, else `$USER`'s, checked as a given one is; with neither, the refusal names
    /// `USER`. That `lane` reads `USER` is the cache verb's process test's (`bin/buildcache/tests/cache.rs`,
    /// `with_no_lane_a_missing_or_bad_user_is_refused_by_name`).
    #[test]
    fn the_lane_is_the_given_one_else_the_users_name() {
        let user = Some("dv-p02".to_string());
        assert_eq!(lane_from(None, user.clone()), Ok("dv-p02".into()));
        assert_eq!(lane_from(Some("a".into()), user), Ok("a".into()));
        let refused = lane_from(None, Some("../x".into())).unwrap_err();
        assert!(refused.starts_with("lane \"../x\" refused: "), "{refused}");
        assert_eq!(
            lane_from(None, None).unwrap_err(),
            "USER is unset: pass --lane"
        );
    }

    #[test]
    fn a_given_lane_is_checked_before_it_is_used() {
        assert_eq!(lane(Some("dv-p01".into())), Ok("dv-p01".into()));
        for bad in ["../x", "a b", "$(HOME)", "-p", ""] {
            let why = lane(Some(bad.into())).unwrap_err();
            assert!(why.starts_with(&format!("lane {bad:?} refused: ")), "{why}");
        }
    }
}
