//! Where a symlink among a key's inputs leads. Git's row for a link is its target's path as text; the build reads
//! the file or the folder behind it, which may be ignored, or tracked where no rule looks. So the key takes what
//! a link it follows resolves to as well (`inputs.rs` says which it follows), and one it cannot follow to
//! something inside the checkout refuses the key: a file outside it is one no manifest holds.

use super::check_path;
use std::fs;
use std::path::Path;

/// What a link resolves to, as a path under the checkout (`""` is the checkout itself).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::apppack) enum Target {
    File(String),
    Folder(String),
}

/// What the link at `link` under the checkout `root` (canonical) leads to, through every link on the way; or why
/// the key cannot hold it: it dangles or loops, or leads outside the checkout.
pub(in crate::apppack) fn target(root: &Path, link: &str) -> Result<Target, String> {
    let to = fs::canonicalize(root.join(link))
        .map_err(|e| format!("{link}: a link that does not resolve: {e}"))?;
    let outside = || format!("{link} links outside the checkout, to {}", to.display());
    let rel = to.strip_prefix(root).map_err(|_| outside())?;
    let rel = rel.to_str().ok_or_else(outside)?;
    if to.is_dir() {
        return Ok(Target::Folder(rel.to_string()));
    }
    check_path(rel).map_err(|why| format!("{link} links to {why}"))?;
    if to.is_file() {
        Ok(Target::File(rel.to_string()))
    } else {
        Err(format!(
            "{link} links to {rel}, which is neither a file nor a folder"
        ))
    }
}
