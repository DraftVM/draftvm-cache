//! A dependency entry as `pod install` and codegen read it: its `root`, and under `platforms.ios` its `podspecPath`
//! and the files its `scriptPhases` read; each level read whole through `value::fields` (an array through
//! `value::members`). What may name one of these unseen, a computed key or a spread the reader cannot list, is `off`:
//! no key holds what it cannot see. A library's own config (`dependency`) is read the same way, its `platforms`
//! alone.

use super::value::{self, Value};
use super::Reader;

impl Reader<'_> {
    /// The exported `dependencies`, given at `line`: each entry it may hold, through what it spreads.
    pub(super) fn roots(&mut self, deps: &Value, line: usize) {
        let f = value::fields(deps, line, &mut self.seen.deps, &mut self.steps);
        if let Some(at) = f.unlisted {
            self.unseen(
                at,
                "dependencies spreads a value whose entries the reader cannot list",
            );
        }
        for (name, entry, at) in f.keys {
            let name = name.unwrap_or("?");
            #[cfg(test)]
            if let Some(names) = self.dep_names.as_mut() {
                names.insert(name.to_string());
            }
            self.dependency(&format!("dependencies.{name}"), entry, at);
        }
    }

    /// One entry (`what` names it, given at `line`): each `root` it may hold, written or spread, is a place; its
    /// `platforms` are read on.
    pub(super) fn dependency(&mut self, what: &str, entry: &Value, line: usize) {
        let f = value::fields(entry, line, &mut self.seen.entries, &mut self.steps);
        self.hidden(what, &f, "its root or its iOS pod");
        for (key, v, at) in f.keys {
            match key {
                Some("root") => self.places.push((format!("{what}.root"), v.clone(), at)),
                Some("platforms") => self.platforms(what, v, at),
                _ => {}
            }
        }
    }

    /// `<what>.platforms`: its `ios` read on; another platform's are no input of an iOS build.
    pub(super) fn platforms(&mut self, what: &str, v: &Value, line: usize) {
        let what = format!("{what}.platforms");
        let f = value::fields(v, line, &mut self.seen.platforms, &mut self.steps);
        self.hidden(&what, &f, "its iOS pod");
        for (_, ios, at) in f.keys.iter().filter(|(k, ..)| *k == Some("ios")) {
            self.ios_pod(&what, ios, *at);
        }
    }

    /// `<what>.ios`: `podspecPath` a place (`strict.rs`' finisher: its folder keyed as a native package's); each
    /// `scriptPhases` member read on. `configurations` and `version` name no file.
    pub(super) fn ios_pod(&mut self, what: &str, v: &Value, line: usize) {
        let what = format!("{what}.ios");
        let f = value::fields(v, line, &mut self.seen.ios, &mut self.steps);
        self.hidden(&what, &f, "its podspec or a script phase's file");
        for (key, v, at) in f.keys {
            match key {
                Some("podspecPath") => {
                    self.podspecs
                        .push((format!("{what}.podspecPath"), v.clone(), at))
                }
                Some("scriptPhases") => self.phases(&what, v, at),
                _ => {}
            }
        }
    }

    /// `<what>.scriptPhases`: a phase with a `path` reads that file into the build (`pod install` reads it from its
    /// package's folder, `File.expand_path(path, root)`), which no rule of recipe RN keys: a doubt, and `off` when it
    /// may be outside the checkout (absolute, climbing out of its package, or none the reader can name). A phase with
    /// no `path` is its script, keyed with the config.
    pub(super) fn phases(&mut self, what: &str, v: &Value, line: usize) {
        let what = format!("{what}.scriptPhases");
        let m = value::members(v, line, &mut self.seen.phases, &mut self.steps);
        if let Some(at) = m.unlisted {
            self.unseen(
                at,
                &format!(
                    "{what} holds what the reader cannot list, which may name a file a phase reads"
                ),
            );
        }
        for (phase, at) in m.items {
            let f = value::fields(phase, at, &mut self.seen.phase, &mut self.steps);
            self.hidden(&what, &f, "a file a phase reads");
            for (_, path, at) in f.keys.iter().filter(|(k, ..)| *k == Some("path")) {
                self.phase_path(&what, path, *at);
            }
        }
    }

    /// A phase's `path`: each value it may be.
    pub(super) fn phase_path(&mut self, what: &str, v: &Value, line: usize) {
        let doubt = || {
            (line, format!("{what}: a phase's path, a file pod install reads into the build that no rule keys"))
        };
        let mut seen = std::collections::HashSet::new();
        for p in value::each_in(v, &mut seen, &mut self.steps) {
            match p {
                // No path: `if phase["path"]` is false.
                Value::Lit => {}
                Value::Str(s) if s.starts_with('/') => {
                    self.places.push((format!("{what} path"), p.clone(), line));
                }
                Value::Str(s)
                    if super::posix::segments(s, true).split('/').next() == Some("..") =>
                {
                    self.unseen(
                        line,
                        &format!("{what}: a phase's path that climbs out of its package's folder"),
                    );
                }
                Value::Str(_) | Value::Installed(_) => self.doubt(doubt()),
                Value::Path(_) | Value::Abs(_) => {
                    self.doubt(doubt());
                    self.places.push((format!("{what} path"), p.clone(), line));
                }
                Value::Unknown
                | Value::Obj(_)
                | Value::Arr(_)
                | Value::Alt(_)
                | Value::PathModule
                | Value::PathFn(_)
                | Value::Helper(_) => {
                    self.unseen(
                        line,
                        &format!("{what}: a phase's path the reader cannot place"),
                    );
                }
            }
        }
    }

    /// A library's own config, `dependency` (given at `line`): its `platforms` read as an entry's.
    pub(super) fn library(&mut self, v: &Value, line: usize) {
        let f = value::fields(v, line, &mut self.seen.entries, &mut self.steps);
        self.hidden("dependency", &f, "its iOS script phases");
        for (_, platforms, at) in f.keys.iter().filter(|(k, ..)| *k == Some("platforms")) {
            self.platforms("dependency", platforms, *at);
        }
    }

    /// `off` when `f` may hold a key the reader cannot see: a computed key, or a spread or a value it cannot list,
    /// any of which may name `may_name`.
    fn hidden(&mut self, what: &str, f: &value::Fields, may_name: &str) {
        let computed = f.keys.iter().find(|(k, ..)| k.is_none()).map(|k| k.2);
        if let Some(at) = computed.or(f.unlisted) {
            let why = format!(
                "{what} holds a computed key or a spread the reader cannot list, which may name {may_name}"
            );
            self.unseen(at, &why);
        }
    }

    /// A reason no key can hold the config: what may name a folder the reader cannot see.
    pub(super) fn unseen(&mut self, line: usize, why: &str) {
        self.unseen.push((line, why.to_string()));
    }
}
