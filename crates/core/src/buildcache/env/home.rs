//! The home as the cache's digests write it: one placeholder for the build's home, in the namespace's home map and in
//! the app pack key's environment values, so two lanes, two accounts and two Macs share them.

use super::canonical;
use std::path::Path;

/// The home as the cache's digests write it: `/Users/<lane>` for the canonical path of the build's home, so two
/// lanes, two accounts and two Macs share them.
pub(crate) const HOME_TEMPLATE: &str = "/Users/<lane>";

/// `value` with the build's `home` (its path as given, and its canonical path) written as `HOME_TEMPLATE` where a path
/// in it starts with the home: at the value's start or after a `:`, a list's separator (`PATH`), and up to a `/`, a
/// `:` or the value's end. So `/Users/a/bin` and `/x:/Users/a` take the template, and `/Users/ab`, `-I/Users/a/inc` and
/// `/Volumes/data/Users/a/sdk` do not: what the key cannot tell is the home stays keyed as it is. A home of `/` or none
/// templates nothing.
pub(crate) fn home_templated(value: &str, home: &Path) -> String {
    let (given, real) = (
        home.display().to_string(),
        canonical(home).display().to_string(),
    );
    let mut homes = vec![given, real];
    homes.sort_by_key(|h| std::cmp::Reverse(h.len()));
    homes.dedup();
    let mut out = value.to_string();
    for home in homes.iter().filter(|h| h.len() > 1) {
        out = path_starts(&out, home, HOME_TEMPLATE);
    }
    out
}

/// `s` with each `from` that starts a path of a `:`-separated list and is a whole number of its components (`home_templated`)
/// replaced by `to`.
fn path_starts(s: &str, from: &str, to: &str) -> String {
    let (mut out, mut rest, mut before) = (String::with_capacity(s.len()), s, None);
    while let Some(at) = rest.find(from) {
        let starts = rest[..at]
            .chars()
            .next_back()
            .or(before)
            .is_none_or(|c| c == ':');
        let after = rest[at + from.len()..].chars().next();
        let ends = after.is_none_or(|c| matches!(c, '/' | ':'));
        out.push_str(&rest[..at]);
        out.push_str(if starts && ends { to } else { from });
        // What precedes the next match, when it follows this one at once, is this one's last character.
        before = from.chars().next_back();
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}
