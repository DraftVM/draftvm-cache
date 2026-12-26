//! The argv filter: an agent fixes a build as a person would, by moving DerivedData or turning a cache setting, which
//! throws away the kept tree or moves a store path into every key; so those of its arguments are removed, ours apply,
//! and the result names each one. `clean` is allowed: it runs as a cached clean build. A default that changes no key
//! (`DEFAULTS`, the dSYM's) is the agent's when it sets one. An agent's `-xcconfig` outranks every setting on the
//! command line, ours too, so the build reads it and the files it includes as Xcode does and passes a copy without
//! what it owns. An option's value is kept beside it, never read as an action or a setting. A dash-option that is not
//! one of xcodebuild's flags and ends what passes, actions aside, may take the build's next argument as its value: it
//! refuses the build, as does `-action`, an action the build would read as a value.

mod agent_xcconfig;
pub(crate) mod defaults;
mod options;
mod xcconfig;

use super::env::{is_default, swift_flags, ALWAYS};
use super::Reason;
pub(crate) use agent_xcconfig::{
    StoredDefault, ENV_XCCONFIG, OVERRIDING_DEFAULT, XCODEBUILD_DOMAIN,
};
pub(crate) use defaults::{overriding_default, DEFAULTS_BIN};
use options::{FLAGS, VALUE_OPTIONS};
use std::path::Path;
pub(crate) use xcconfig::Assignment;

/// The options that take a value and that the build owns.
const OWNED_OPTIONS: [&str; 3] = [
    "-derivedDataPath",
    "-packageCachePath",
    "-clonedSourcePackagesDirPath",
];

/// Every other one is the build's, including one a later Xcode adds.
const KEPT_CACHE_SETTINGS: [&str; 2] = [REMARKS, "COMPILATION_CACHE_VALIDATE_POST_BUILD"];

/// The other settings the build owns, beside `env::ALWAYS`'s: the six prefix-mapping settings change every key, and
/// the two per-language switches turn caching off for Clang or Swift alone.
const OWNED_SETTINGS: [&str; 8] = [
    "SWIFT_ENABLE_PREFIX_MAPPING",
    "CLANG_ENABLE_PREFIX_MAPPING",
    "SWIFT_ENABLE_PROJECT_PREFIX_MAPPING",
    "CLANG_ENABLE_PROJECT_PREFIX_MAPPING",
    "SWIFT_OTHER_PREFIX_MAPPINGS",
    "CLANG_OTHER_PREFIX_MAPPINGS",
    "CLANG_ENABLE_COMPILE_CACHE",
    "SWIFT_ENABLE_COMPILE_CACHE",
];

/// The setting the build merges rather than drops: the agent's flags stay, ours (`-driver-batch-count`) follow.
const SWIFT_FLAGS: &str = "OTHER_SWIFT_FLAGS";

/// The option naming an xcconfig, which outranks the command line: the agent's, and the build's copy of it.
pub(crate) const XCCONFIG_OPTION: &str = "-xcconfig";

/// The remarks setting: `<REMARKS>=YES` makes Xcode print `Cache hit` or `Cache miss` per cacheable task.
pub(crate) const REMARKS: &str = "COMPILATION_CACHE_ENABLE_DIAGNOSTIC_REMARKS";

/// The option naming an action as its value, which xcodebuild reads as that action (`-action clean` shows clean's
/// settings): the build reads only a bare action, so it is refused (`check`).
const ACTION_OPTION: &str = "-action";

/// xcodebuild's actions, which go first on its command line; `install`, `installhdrs` and `installapi` are taken as
/// actions too (`-showBuildSettings` reads `ACTION = install`, Xcode 27.2), and `install` puts the app in `DSTROOT`,
/// keeping its build data apart from the kept tree's.
const ACTIONS: [&str; 12] = [
    "clean",
    "build",
    "build-for-testing",
    "analyze",
    "archive",
    "test",
    "test-without-building",
    "docbuild",
    "installsrc",
    "install",
    "installhdrs",
    "installapi",
];

/// The agent's arguments after the filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentArgs {
    /// What passes through, in order, each option of `VALUE_OPTIONS` beside its value (`read` tells them apart).
    pub kept: Vec<String>,
    /// The options and settings removed or merged, once each, for the result's `cache.overridden`.
    pub overridden: Vec<String>,
    /// The agent's own `OTHER_SWIFT_FLAGS`, the last given (xcodebuild's own rule), for `merge_swift_flags`.
    pub swift_flags: Option<String>,
    /// Each `-xcconfig` the agent gave, as given, in order, for `read_xcconfig`: xcodebuild takes one.
    pub xcconfig: Vec<String>,
    /// `XCODE_XCCONFIG_FILE` as the build's environment holds it, set by the runner, for `read_xcconfig`: xcodebuild
    /// reads it above `-xcconfig`, so the build reads it as it reads that and runs xcodebuild without it.
    pub env_xcconfig: Option<String>,
    /// The build user's `OverridingXCConfigPath` default, set by the runner, for `check`: it replaces every
    /// `-xcconfig`, so the build is refused.
    pub default_xcconfig: Option<StoredDefault>,
    /// What the build keeps of that file and its includes (`read_xcconfig`), in Xcode's order; empty without one.
    pub from_xcconfig: Vec<Assignment>,
}

/// The agent's arguments without the ones the build owns, and the names removed. The argument after an option of
/// `VALUE_OPTIONS` is its value whatever it is spelled like, as xcodebuild reads it, so it is kept beside it; the
/// build's own options and `-xcconfig` are the build's wherever they stand.
pub(crate) fn filter_agent_args(args: &[String]) -> AgentArgs {
    let mut out = AgentArgs {
        kept: Vec::new(),
        overridden: Vec::new(),
        swift_flags: None,
        xcconfig: Vec::new(),
        env_xcconfig: None,
        default_xcconfig: None,
        from_xcconfig: Vec::new(),
    };
    let mut it = args.iter();
    let mut pairing = Pairing::default();
    while let Some(a) = it.next() {
        let named = setting(a);
        if OWNED_OPTIONS.contains(&a.as_str()) {
            out.name_overridden(a);
            it.next();
        } else if a == XCCONFIG_OPTION {
            // With no file after it, xcodebuild would take our first setting for one: `read_xcconfig` refuses it.
            out.xcconfig.push(it.next().cloned().unwrap_or_default());
        } else if !pairing.after_option {
            match named {
                Some((SWIFT_FLAGS, value)) => {
                    out.name_overridden(SWIFT_FLAGS);
                    out.swift_flags = Some(value.to_string());
                }
                Some((name, _)) if owned(name) => out.name_overridden(name),
                _ => out.keep(a, &mut pairing),
            }
        } else {
            out.keep(a, &mut pairing);
        }
    }
    out
}

/// A command-line setting as xcodebuild reads it, or a user default after its `-` (`agent_xcconfig::sets_the_default`):
/// its name before the first `=` (`name`), and its value after it.
fn setting(arg: &str) -> Option<(&str, &str)> {
    let (text, value) = arg.split_once('=')?;
    Some((name(text), value))
}

/// A name as xcodebuild reads it: cut at a `[`, then trimmed at both ends of Rust's whitespace and U+200B, the one
/// other character xcodebuild strips there, so `" FOO=1"`, `"FOO\u{200b}=1"` and `"FOO[x=1"` each set `FOO`, and `"-
/// OverridingXCConfigPath=x"` that default. Where the two differ the reader takes more as the name: xcodebuild keeps
/// U+0085 at either end and a trailing LF, CR, U+2028 or U+2029, reads `"FOO\u{200b}[x=1"` as `FOO\u{200b}`, and does
/// not cut a default at `[`.
fn name(text: &str) -> &str {
    let text = text.split_once('[').map_or(text, |(n, _)| n);
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{200b}')
}

/// xcodebuild's reading of the arguments in order, the one rule the filter and `AgentArgs::read` share: the argument
/// after an option of `VALUE_OPTIONS` is that option's value whatever it is spelled like, never an action or a
/// setting; else one of `ACTIONS` is an action.
#[derive(Default)]
struct Pairing {
    /// The last argument read is an option of `VALUE_OPTIONS` still without its value.
    after_option: bool,
}

impl Pairing {
    fn role(&mut self, a: &str) -> Role {
        let role = match (self.after_option, ACTIONS.contains(&a)) {
            (true, _) => Role::Value,
            (false, true) => Role::Action,
            (false, false) => Role::Other,
        };
        self.after_option = role == Role::Other && VALUE_OPTIONS.contains(&a);
        role
    }
}

/// What an argument that passes is to xcodebuild (`AgentArgs::read`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Action,
    /// The value of the option before it.
    Value,
    Other,
}

impl AgentArgs {
    /// What refuses the build before xcodebuild runs, as the result's reason and the log's line, else
    /// `read_xcconfig`'s notes: `-action` or a trailing option that is not a flag (`trailing_option`), `args_refused`,
    /// then the user's `OverridingXCConfigPath` default, an argument naming it, or an xcconfig Xcode would fail,
    /// `xcconfig_refused`.
    pub(crate) fn check(
        &mut self,
        dir: &Path,
        developer_dir: &Path,
        lane: u32,
    ) -> Result<Vec<String>, (Reason, String)> {
        if self.kept.iter().any(|a| a == ACTION_OPTION) {
            return Err((
                Reason::ArgsRefused,
                format!(
                    "{ACTION_OPTION} names the action as its value, which the build reads only as a bare word: give \
                     the action alone, archive in place of {ACTION_OPTION} archive"
                ),
            ));
        }
        if let Some(option) = self.trailing_option() {
            return Err((
                Reason::ArgsRefused,
                format!(
                    "{option} ends your arguments, actions aside, and is not one of xcodebuild's flags, so it may \
                     take what the build passes next, its -xcconfig or its first setting, as its value: give an \
                     option its value after it, write a user default as -name=value (xcodebuild refuses -name \
                     value), or put a flag a newer Xcode added before another of your options"
                ),
            ));
        }
        if let Some(found) = &self.default_xcconfig {
            return Err((
                Reason::XcconfigRefused,
                agent_xcconfig::default_refused(found),
            ));
        }
        if let Some(a) = self
            .kept
            .iter()
            .find(|a| agent_xcconfig::names_the_default(a))
        {
            return Err((Reason::XcconfigRefused, agent_xcconfig::argument_refused(a)));
        }
        self.read_xcconfig(dir, developer_dir, lane)
            .map_err(|why| (Reason::XcconfigRefused, why))
    }

    /// The last argument that passes, actions aside since `argv` puts them first, when it is a dash-option with no
    /// `=` or `:` that is not one of `FLAGS`: the build's own arguments follow it, and it may take the first as its
    /// value. An option's value counts too, since xcodebuild may read one spelled like an option as an option. The
    /// build's options and `-xcconfig` never pass.
    fn trailing_option(&self) -> Option<&str> {
        self.rest()
            .last()
            .filter(|a| a.starts_with('-') && !a.contains(['=', ':']) && !FLAGS.contains(a))
    }

    /// Each argument that passes with what xcodebuild reads it as, in order (`Pairing`).
    fn read(&self) -> impl Iterator<Item = (Role, &str)> {
        let mut pairing = Pairing::default();
        self.kept.iter().map(move |a| (pairing.role(a), a.as_str()))
    }

    /// Keeps `a`, read in order by `pairing`.
    fn keep(&mut self, a: &str, pairing: &mut Pairing) {
        pairing.role(a);
        self.kept.push(a.to_string());
    }

    /// The agent's actions, in order: `argv` puts them first.
    pub(crate) fn actions(&self) -> impl Iterator<Item = &str> {
        self.read()
            .filter(|(r, _)| *r == Role::Action)
            .map(|(_, a)| a)
    }

    /// What else passes, in order, each value beside its option.
    pub(crate) fn rest(&self) -> impl Iterator<Item = &str> {
        self.read()
            .filter(|(r, _)| *r != Role::Action)
            .map(|(_, a)| a)
    }

    /// True when the agent passed `arg` itself, not as an option's value.
    pub(crate) fn gives(&self, arg: &str) -> bool {
        self.read().any(|(r, a)| r != Role::Value && a == arg)
    }

    /// True when the agent's own arguments or its xcconfig set `key` for every build: an assignment under a condition
    /// (`[config=Release]`) leaves ours for the builds it does not match, and outranks ours where it does.
    pub(crate) fn sets(&self, key: &str) -> bool {
        self.read()
            .any(|(r, a)| r != Role::Value && setting(a).is_some_and(|(name, _)| name == key))
            || self
                .from_xcconfig
                .iter()
                .any(|a| a.name == key && a.conditions.is_empty())
    }

    /// True when the agent's xcconfig sets `key` under any condition, so ours may not be what a build gets.
    pub(crate) fn xcconfig_sets(&self, key: &str) -> bool {
        self.from_xcconfig.iter().any(|a| a.name == key)
    }

    /// Names `n` in `overridden`, once.
    fn name_overridden(&mut self, n: &str) {
        if !self.overridden.iter().any(|o| o == n) {
            self.overridden.push(n.to_string());
        }
    }
}

/// `settings` with the agent's `OTHER_SWIFT_FLAGS` in place of `$(inherited)` in ours; without ours (an uncached
/// build), the agent's as given.
pub(crate) fn merge_swift_flags(
    settings: &[(String, String)],
    agent: Option<&str>,
) -> Vec<(String, String)> {
    let Some(agent) = agent else {
        return settings.to_vec();
    };
    let mut out = settings.to_vec();
    match out.iter_mut().find(|(k, _)| k == SWIFT_FLAGS) {
        Some((_, v)) => *v = swift_flags(agent),
        None => out.push((SWIFT_FLAGS.to_string(), agent.to_string())),
    }
    out
}

/// `settings` without each default (`DEFAULTS`) the agent sets in its arguments or its xcconfig, so the agent's value
/// is the only one: of two on the command line xcodebuild takes the last, ours, and the xcconfig outranks both. Nothing
/// of the agent's goes, so nothing is `overridden`.
pub(crate) fn yield_defaults(
    settings: Vec<(String, String)>,
    agent: &AgentArgs,
) -> Vec<(String, String)> {
    settings
        .into_iter()
        .filter(|(k, _)| !(is_default(k) && agent.sets(k)))
        .collect()
}

fn owned(key: &str) -> bool {
    (key.starts_with("COMPILATION_CACHE_") && !KEPT_CACHE_SETTINGS.contains(&key))
        || OWNED_SETTINGS.contains(&key)
        || ALWAYS.iter().any(|(k, _)| *k == key)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_env;
#[cfg(test)]
mod tests_lane;
#[cfg(test)]
mod tests_names;
#[cfg(test)]
mod tests_owned;
#[cfg(test)]
mod tests_trailing;
#[cfg(test)]
mod tests_values;
