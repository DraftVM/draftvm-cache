//! The exported object as the CLI and codegen read it: The exported `dependencies` and each entry in it are read
//! through `value::fields` alone, which follows what they spread (`entry.rs`); the export, `project` and
//! `project.ios` read the keys written, since the position rule makes a spread or a computed key there a doubt.

use super::value::{self, Value};
use super::{Assign, Export, Reader};
use std::collections::HashMap;
use std::rc::Rc;

impl Reader<'_> {
    pub(super) fn exported(&mut self) {
        if let Some(export) = self.export.take() {
            self.export_object(&export);
        } else {
            let why = "no export; the reader reads one `module.exports = {...}` or `export default {...}`";
            self.doubt((1, why.to_string()));
        }
        self.positions();
    }

    /// One sweep over both, sorted.
    fn positions(&mut self) {
        let mut spots = std::mem::take(&mut self.spots);
        let mut allowed = std::mem::take(&mut self.allowed);
        spots.sort_unstable();
        allowed.sort_unstable();
        self.steps += spots.len() + allowed.len();
        // `reach`: the furthest end of the spans that start at or before the spot, each span taken once.
        let (mut spans, mut reach) = (allowed.into_iter().peekable(), 0);
        for (at, line) in spots {
            while let Some((_, end)) = spans.next_if(|(start, _)| *start <= at) {
                reach = reach.max(end);
            }
            if at >= reach {
                let why = "a spread or a computed key outside the exported dependencies";
                self.doubt((line, why.to_string()));
            }
        }
    }

    pub(super) fn export_object(&mut self, export: &Export) {
        let Value::Obj(o) = &export.value else {
            return self.doubt((export.line, "the export is no object literal".to_string()));
        };
        for e in kept(o.written()) {
            match e.key.as_str() {
                "project" => self.project(e),
                "dependencies" => {
                    self.deps_ident = e.ident.clone();
                    self.allowed.push(e.span);
                    self.roots(&e.value, e.line);
                }
                "dependency" => {
                    self.allowed.push(e.span);
                    self.library(&e.value, e.line);
                }
                "platforms" => self.doubt((
                    e.line,
                    "platforms, which can replace how the CLI finds the iOS project".to_string(),
                )),
                "reactNativePath" => {
                    self.places
                        .push(("reactNativePath".to_string(), e.value.clone(), e.line))
                }
                _ => {}
            }
        }
        self.assigned(export);
    }

    pub(super) fn project(&mut self, e: &value::Entry) {
        let Value::Obj(p) = &e.value else {
            return self.doubt((e.line, "project is no object literal".to_string()));
        };
        for x in kept(p.written()) {
            match x.key.as_str() {
                "ios" => self.ios(x),
                "android" | "windows" => {}
                k => self.doubt((
                    x.line,
                    format!("project.{k}, a platform the reader does not read"),
                )),
            }
        }
    }

    pub(super) fn ios(&mut self, x: &value::Entry) {
        let Value::Obj(i) = &x.value else {
            return self.doubt((x.line, "project.ios is no object literal".to_string()));
        };
        for s in kept(i.written()).filter(|s| s.key == "sourceDir") {
            self.source_dir = match &s.value {
                Value::Str(dir) if !dir.is_empty() => Some(dir.clone()),
                v => {
                    let why = "project.ios.sourceDir is no string literal";
                    self.doubt((s.line, why.to_string()));
                    // Still a place: one outside the checkout, or one the reader cannot place, has no key.
                    let what = "project.ios.sourceDir".to_string();
                    self.places.push((what, v.clone(), s.line));
                    None
                }
            };
        }
    }

    /// The entries set by statements: each the exported `dependencies`' own, or a doubt.
    pub(super) fn assigned(&mut self, export: &Export) {
        #[cfg(test)]
        self.dep_names_of(export);
        let assigns = std::mem::take(&mut self.assigns);
        // Once for every statement: how many consts hold each object, and whether the export's `dependencies` is
        // written in it.
        let mut held: HashMap<usize, usize> = HashMap::new();
        for b in self.consts.values() {
            if let Value::Obj(o) = &b.value {
                *held.entry(Rc::as_ptr(o) as usize).or_default() += 1;
            }
        }
        let written = match export.name.as_ref().and_then(|n| self.consts.get(n)) {
            Some(super::Binding {
                value: Value::Obj(o),
                ..
            }) => o.written(),
            _ => &[],
        };
        let inline = written
            .iter()
            .rfind(|e| e.key == "dependencies")
            .is_some_and(|e| e.inline);
        self.steps += self.consts.len() + written.len() + assigns.len();
        for a in &assigns {
            if self.tied(a, export, &held, inline) {
                self.allowed.push(a.span);
                self.dependency(&format!("dependencies.{}", a.key), &a.value, a.line);
            } else {
                let why = format!(
                    "an entry set in `{}`, which the reader cannot tie to the exported dependencies alone",
                    a.target
                );
                self.doubt((a.line, why));
            }
        }
    }

    /// True when `a` sets an entry of the exported object's `dependencies` and of nothing else: its const is used
    /// once, as that `dependencies` (or, nested, as the export, its `dependencies` an object literal written there,
    /// `inline`), and no other const holds its object (`const E = D` names one object twice; `held` counts them).
    pub(super) fn tied(
        &self,
        a: &Assign,
        export: &Export,
        held: &HashMap<usize, usize>,
        inline: bool,
    ) -> bool {
        let Some(b) = self.consts.get(&a.target) else {
            return false;
        };
        let Value::Obj(o) = &b.value else {
            return false;
        };
        if b.refs != 1 || held.get(&(Rc::as_ptr(o) as usize)) != Some(&1) {
            return false;
        }
        if a.nested {
            export.name.as_deref() == Some(a.target.as_str()) && inline
        } else {
            self.deps_ident.as_deref() == Some(a.target.as_str())
        }
    }

    #[cfg(test)]
    pub(super) fn dep_names_of(&mut self, export: &Export) {
        let any = match &export.value {
            Value::Obj(o) => o
                .written()
                .iter()
                .filter(|e| e.key == "dependencies")
                .any(|e| {
                    let f = value::fields(&e.value, e.line, &mut Default::default(), &mut 0);
                    f.unlisted.is_some() || f.indexed || f.keys.iter().any(|(k, ..)| k.is_none())
                }),
            _ => true,
        };
        if any {
            self.dep_names = None;
        }
        if let Some(names) = self.dep_names.as_mut() {
            names.extend(self.assigns.iter().map(|a| a.key.clone()));
        }
    }
}

/// The entries JavaScript keeps: of a key named twice, the last (a doubt already).
fn kept(entries: &[value::Entry]) -> impl Iterator<Item = &value::Entry> {
    let last: HashMap<&str, usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.key.as_str(), i))
        .collect();
    entries
        .iter()
        .enumerate()
        .filter(move |(i, e)| last.get(e.key.as_str()) == Some(i))
        .map(|(_, e)| e)
}
