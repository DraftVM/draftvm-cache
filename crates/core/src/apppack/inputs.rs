//! The rows a key is made from, beyond the recipe's choice of what git lists: the ignored files the build reads
//! (`manifest/hidden.rs`), and what each symlink among them all leads to (`manifest/links.rs`). A link's folder may
//! hold more links, so the two are found in rounds, each bounded.
//!
//! Every link is a row of its target's text, so a retarget moves the key: the ones among the recipe's rows and the
//! ignored files, and every other link git lists or the ignored-file walk meets (`config/current -> dev`, on the way
//! to a native source both folders hold). Which are followed, and so can refuse the key: one among the recipe's rows
//! that git lists, one under an iOS folder or a native package (`Chosen::native`), and one whose name or whose
//! target's name is a native source's. Any other is that row and no more (a virtualenv's `python`, a dangling temp
//! link): what it leads to is never read, so it refuses nothing, and a file only such a link names is keyed by its
//! own row or not at all.

use super::manifest::{built, ignored_under, inside, listed, rows_on_disk, target};
use super::manifest::{Ignored, Manifest, Mode, Reads, Row, Target};
use super::recipe_rn;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// The most links a key follows, and how many rounds of links found behind links.
const BOUNDS: Bounds = Bounds {
    links: 1024,
    rounds: 8,
};

pub(super) struct Bounds {
    pub links: usize,
    pub rounds: usize,
}

/// What the recipe chose: its rows of the manifest, the folders whose every ignored file is an input too, the
/// build's own output folders, and the iOS folders and native packages, where a link git ignores is followed.
#[derive(Debug)]
pub(super) struct Chosen {
    pub rows: Vec<Row>,
    pub whole: BTreeSet<String>,
    pub outputs: BTreeSet<String>,
    pub native: BTreeSet<String>,
}

/// True for a link the key follows (the module's words): `own` holds the recipe's own links. One whose target
/// cannot be read is followed, and refused there.
fn follows(root: &Path, native: &BTreeSet<String>, own: &BTreeSet<String>, link: &str) -> bool {
    let named = recipe_rn::native_ext;
    own.contains(link)
        || native.iter().any(|dir| inside(link, dir))
        || named(link)
        || fs::read_link(root.join(link)).map_or(true, |to| to.to_str().is_none_or(named))
}

/// The key's inputs, sorted by path: the chosen rows, the ignored files the build reads, and for each link among
/// them the file it leads to or every row of the folder it leads to. An `Err` is a checkout the key cannot hold.
pub(super) fn inputs(manifest: &Manifest, chosen: Chosen) -> Result<Vec<Row>, String> {
    inputs_within(manifest, chosen, &BOUNDS)
}

fn inputs_within(manifest: &Manifest, chosen: Chosen, bounds: &Bounds) -> Result<Vec<Row>, String> {
    let Chosen {
        rows,
        mut whole,
        outputs,
        mut native,
    } = chosen;
    let mut inputs: BTreeMap<String, Row> = rows.into_iter().map(|r| (r.path.clone(), r)).collect();
    let add = |inputs: &mut BTreeMap<String, Row>, rows: Vec<Row>| {
        for row in rows {
            inputs.entry(row.path.clone()).or_insert(row);
        }
    };
    // The recipe's own links are followed for being listed; every other link git lists is a row and no more.
    let is_link = |r: &&Row| r.mode == Mode::Link;
    let own: BTreeSet<String> = inputs
        .values()
        .filter(is_link)
        .map(|r| r.path.clone())
        .collect();
    add(
        &mut inputs,
        manifest.rows.iter().filter(is_link).cloned().collect(),
    );
    let (mut followed, mut list) = (BTreeSet::new(), true);
    // Listed once for every round: a folder made whole later takes its ignored files from the same listing.
    let listing = Ignored::of(manifest)?;
    for _ in 0..bounds.rounds {
        let reads = Reads {
            whole: &whole,
            outputs: &outputs,
            // Rule 10's extensions: a native source is an input wherever it is.
            native: recipe_rn::native_ext,
            also: recipe_rn::read_anywhere,
        };
        if list {
            let found = ignored_under(manifest, &listing, &reads, &|p| inputs.contains_key(p))?;
            add(&mut inputs, found);
        }
        // Asked again each round: a folder a link was followed to makes the links in it ones to follow.
        let links: Vec<String> = inputs
            .values()
            .filter(|r| r.mode == Mode::Link && !followed.contains(&r.path))
            .filter(|r| follows(&manifest.root, &native, &own, &r.path))
            .map(|r| r.path.clone())
            .collect();
        if links.is_empty() {
            return Ok(inputs.into_values().collect());
        }
        let (mut files, mut folders) = (BTreeSet::new(), Vec::new());
        for link in links {
            match target(&manifest.root, &link)? {
                Target::File(path) => match manifest.row(&path) {
                    Some(row) => add(&mut inputs, vec![row.clone()]),
                    None => drop(files.insert(path)),
                },
                // Under a `build` folder the ignored files are no rows (`Reads::takes`), so the folder is not keyed.
                Target::Folder(dir) if listed(&dir) && !reads.output(&dir) && !built(&dir) => {
                    add(&mut inputs, manifest.under(&dir).cloned().collect());
                    folders.push(dir);
                }
                Target::Folder(dir) => {
                    return Err(format!(
                        "{link} links to {dir}, a folder the key does not list"
                    ));
                }
            }
            followed.insert(link);
            if followed.len() > bounds.links {
                return Err(format!(
                    "more than {} links among the key's inputs",
                    bounds.links
                ));
            }
        }
        files.retain(|p| !inputs.contains_key(p));
        add(&mut inputs, rows_on_disk(manifest, files.into_iter())?);
        // A folder not yet read whole has ignored files of its own to list.
        list = false;
        for dir in folders {
            let read = whole.iter().any(|w| inside(&dir, w));
            list |= !read && whole.insert(dir.clone());
            // The build reads through the link, so a link inside the folder is followed like one in an iOS folder.
            native.insert(dir);
        }
    }
    Err(format!(
        "links lead to links more than {} deep",
        bounds.rounds
    ))
}

#[cfg(test)]
mod tests;
