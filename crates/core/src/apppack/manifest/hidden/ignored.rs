//! git's listing of the files `.gitignore` hides, which `ignored_under` walks for the ones a key reads.

use super::super::{git, initialised, parse_listing, Manifest, Mode, GIT_OUT, GIT_WAIT};
use super::join;
#[cfg(test)]
use super::WORK;
use crate::proc::run;

/// git's listing of the ignored files and folders of the checkout and of each initialised submodule, whose own
/// `.gitignore` hides its own files: each as its path in the checkout, and whether it is a folder ignored whole.
/// One listing serves every round of `inputs.rs`: git's answer depends on the files and the ignore rules, never on
/// which folders a key reads, so a second listing gives the same entries but for a file that appeared between the
/// two, which a file appearing a moment after the second would miss all the same (a lookup reads no snapshot).
pub(in crate::apppack) struct Ignored(pub(super) Vec<(String, bool)>);

impl Ignored {
    pub(in crate::apppack) fn of(manifest: &Manifest) -> Result<Ignored, String> {
        let subs = manifest
            .rows
            .iter()
            .filter(|r| r.mode == Mode::Gitlink)
            .map(|r| r.path.as_str())
            .filter(|link| initialised(&manifest.root, link));
        let mut entries = Vec::new();
        for repo in [""].into_iter().chain(subs) {
            // `--directory`: a folder ignored whole is one entry, so git never walks `node_modules/`; `look` walks
            // the folders that are listed.
            let listed = run(
                "git ls-files -o -i",
                git(&manifest.root.join(repo)).args([
                    "ls-files",
                    "-o",
                    "-i",
                    "--exclude-standard",
                    "--directory",
                    "-z",
                ]),
                b"",
                GIT_WAIT,
                GIT_OUT,
            )?;
            #[cfg(test)]
            WORK.set((WORK.get().0 + 1, WORK.get().1));
            for entry in parse_listing(&listed)? {
                let path = join(repo, entry.strip_suffix('/').unwrap_or(&entry));
                entries.push((path, entry.ends_with('/')));
            }
        }
        Ok(Ignored(entries))
    }
}
