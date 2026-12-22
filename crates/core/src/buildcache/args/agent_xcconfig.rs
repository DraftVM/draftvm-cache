//! The agent's xcconfigs as the build reads them: its `-xcconfig` and the environment's `XCODE_XCCONFIG_FILE`, each
//! read as Xcode reads it with the settings the build owns taken out, and the one copy the build passes in their
//! place; the `OverridingXCConfigPath` default, which no copy can outrank, refuses the build.

use super::xcconfig::{self, Assignment};
use super::{owned, setting, AgentArgs, SWIFT_FLAGS};
use crate::buildcache::env::swift_flags;
use crate::buildcache::this_uid;
use std::path::Path;

/// The environment variable naming an xcconfig xcodebuild reads above `-xcconfig` and the command line: read as the
/// agent's is, and never passed to xcodebuild.
pub(crate) const ENV_XCCONFIG: &str = "XCODE_XCCONFIG_FILE";

/// xcodebuild's defaults domain and the user default there naming an xcconfig it reads in place of every `-xcconfig`:
/// a build whose user has it set is refused (`BuildRequest::default_xcconfig`).
pub(crate) const XCODEBUILD_DOMAIN: &str = "com.apple.dt.xcodebuild";
pub(crate) const OVERRIDING_DEFAULT: &str = "OverridingXCConfigPath";

impl AgentArgs {
    /// Reads the agent's `-xcconfig` (one, as xcodebuild takes), then `XCODE_XCCONFIG_FILE`'s file, each with what it
    /// includes as Xcode does (`xcconfig::read`, `take_xcconfig`), `dir` being where xcodebuild runs and the
    /// project's folder: a setting the build owns is dropped and named in `overridden`, as one given alone is,
    /// whatever its condition; the rest is kept as written, `OTHER_SWIFT_FLAGS` named too, as ours follow it
    /// (`xcconfig_text`). Answers the log's lines; an error is the line that refuses the build, since a file read
    /// otherwise than Xcode reads it could hide a setting the build owns. Each file is read with the rights of
    /// `lane`, the uid xcodebuild runs as.
    pub(crate) fn read_xcconfig(
        &mut self,
        dir: &Path,
        developer_dir: &Path,
        lane: u32,
    ) -> Result<Vec<String>, String> {
        let mut notes = Vec::new();
        if self.xcconfig.len() > 1 {
            return Err(format!(
                "-xcconfig is given {} times, and xcodebuild refuses it: option '-xcconfig' may only be provided \
                 once (exit 64): pass one file, which may #include the others",
                self.xcconfig.len()
            ));
        }
        if let Some(given) = self.xcconfig.first().cloned() {
            if given.is_empty() {
                return Err(
                    "-xcconfig names no file, so xcodebuild would read the build's first setting as one: pass a file"
                        .to_string(),
                );
            }
            let named = format!("-xcconfig {given}");
            notes.extend(self.take_xcconfig(&named, &given, dir, developer_dir, lane)?);
        }
        // Xcode reads the environment's file above the -xcconfig's, each `$(inherited)` reaching the one below, which
        // its assignments after the -xcconfig's in one copy resolve to the same.
        if let Some(given) = self.env_xcconfig.clone() {
            if given.is_empty() {
                return Err(format!(
                    "{ENV_XCCONFIG} is set and empty, so xcodebuild would read the project's folder as the file and \
                     fail the build: unset it, or name the file"
                ));
            }
            let named = format!("{ENV_XCCONFIG}={given}");
            notes.extend(self.take_xcconfig(&named, &given, dir, developer_dir, lane)?);
            notes.push(format!(
                "{named} is read as -xcconfig is: its settings go into the build's copy after any -xcconfig's, the \
                 settings the build owns taken out (none may remain), and xcodebuild runs without the variable"
            ));
        }
        Ok(notes)
    }

    /// One xcconfig, `named` for the log, read as Xcode reads it (`xcconfig::read`) from `dir`: each setting the build
    /// owns dropped and named, the rest appended to `from_xcconfig`. Refused unless this process is `lane`'s user,
    /// whose rights xcodebuild reads with: a runner of more rights could put a file the lane cannot read into its build.
    fn take_xcconfig(
        &mut self,
        named: &str,
        given: &str,
        dir: &Path,
        developer_dir: &Path,
        lane: u32,
    ) -> Result<Vec<String>, String> {
        let me = this_uid();
        if lane != me {
            return Err(format!(
                "{named} refused: xcodebuild reads it with the lane's rights (uid {lane}), and this runner runs as \
                 another user (uid {me}), who may read what the lane cannot, so the build does not read it: pass its \
                 settings one by one"
            ));
        }
        let read = xcconfig::read(&dir.join(given), dir, developer_dir).map_err(|why| {
            format!(
                "{named} refused: {why}. The build owns its cache settings and reads an \
                 agent's xcconfig and every file it includes as Xcode does to take them out: fix the file, or pass \
                 its settings one by one"
            )
        })?;
        for a in read.assignments {
            if owned(&a.name) {
                self.name_overridden(&a.name);
                continue;
            }
            if a.name == SWIFT_FLAGS {
                self.name_overridden(SWIFT_FLAGS);
            }
            self.from_xcconfig.push(a);
        }
        Ok(read.notes)
    }

    /// The xcconfig the build passes in place of the agent's, `None` when nothing of it is kept: each of its own
    /// `OTHER_SWIFT_FLAGS` gets our tail when `settings` carries ours, since the file outranks the command line.
    pub(crate) fn xcconfig_text(&self, settings: &[(String, String)]) -> Option<String> {
        if self.from_xcconfig.is_empty() {
            return None;
        }
        let ours = settings.iter().any(|(k, _)| k == SWIFT_FLAGS);
        let rows: Vec<Assignment> = self
            .from_xcconfig
            .iter()
            .map(|a| {
                let mut a = a.clone();
                if ours && a.name == SWIFT_FLAGS {
                    a.value = swift_flags(&a.value);
                }
                a
            })
            .collect();
        Some(xcconfig::render(&rows))
    }
}

/// True for `-OverridingXCConfigPath=<file>`, its name read after the one `-` as xcodebuild reads it (`setting`), so
/// `"- OverridingXCConfigPath =<file>"` too: the default in xcodebuild's argument domain (`man xcodebuild`,
/// `-userdefault=value`), which replaces the `-xcconfig` the build passes as the stored default does.
fn sets_the_default(arg: &str) -> bool {
    arg.strip_prefix('-')
        .and_then(setting)
        .is_some_and(|(k, _)| k == OVERRIDING_DEFAULT)
}

/// True for any argument naming `OverridingXCConfigPath` in any case, which `check` refuses: one `sets_the_default`
/// reads as the default, and any other, a value too, since a spelling the reader misses would replace the build's
/// `-xcconfig` unnamed and a doubt refuses.
pub(super) fn names_the_default(arg: &str) -> bool {
    arg.to_ascii_lowercase()
        .contains(&OVERRIDING_DEFAULT.to_ascii_lowercase())
}

/// The refusal's line for that argument, quoted so whitespace in it shows: for the default, pass its file with
/// `-xcconfig`; for a doubt, which may be a scheme's name or a path and pass no file, rename the thing.
pub(super) fn argument_refused(arg: &str) -> String {
    let (what, then) = if sets_the_default(arg) {
        (
            format!("sets the {OVERRIDING_DEFAULT} user default"),
            "pass the file with -xcconfig",
        )
    } else {
        (
            format!("names {OVERRIDING_DEFAULT} in a form the build cannot rule out as setting that user default"),
            "rename it so it does not hold that word",
        )
    };
    format!(
        "{arg:?} {what}, which xcodebuild reads in place of every -xcconfig, the build's copy too, above the build's \
         settings: {then}"
    )
}

/// A stored `OverridingXCConfigPath` of the build user's, in any domain xcodebuild reads it from: the file it names,
/// and the `defaults` command that deletes it there, which the caller that read it knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredDefault {
    pub path: String,
    pub delete: String,
}

/// The refusal's line when the build user has the default set (`check`), its value quoted so whitespace in it shows.
pub(super) fn default_refused(found: &StoredDefault) -> String {
    format!(
        "the {OVERRIDING_DEFAULT} user default names {:?}, which xcodebuild reads in place of every -xcconfig, the \
         build's copy too, above the build's settings: `{}`, then pass the file with -xcconfig",
        found.path, found.delete
    )
}
