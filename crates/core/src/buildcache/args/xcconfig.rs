//! An agent's xcconfig read as Xcode reads it, so the argv filter can take out what the build owns: the grammar of
//! swift-build's `MacroConfigFileParser.swift` and the includes of its `MacroConfigFileLoader.swift` (both at
//! 9222a8ad), checked against Xcode 27.2 with `-showBuildSettings` and builds of `demo/FrameCounter`. The bytes are
//! the agent's: every input ends in lines or an error, never a panic or an endless read.

mod parse;

use parse::is_space;
pub(crate) use parse::Assignment;
use parse::{parse, Line};
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The deepest chain of includes read; Xcode sets none. A chain past it refuses the build.
const MAX_DEPTH: usize = 16;

/// The most bytes and files read for one xcconfig, an include counted each time it is read, so a file that includes
/// another a few times at each of a few levels cannot make the read long: an app's biggest, a CocoaPods target's, is
/// tens of KB, and 1 MiB of the shortest lines is about 350,000 assignments.
const MAX_BYTES: usize = 1 << 20;
const MAX_FILES: usize = 256;

/// The most cycle notes kept for the log; a count stands for the rest, so a file of self-includes makes a few lines.
const MAX_NOTES: usize = 8;
/// The one device an include may name: an empty file to Xcode, where every other device or FIFO is refused.
const DEV_NULL: &str = "/dev/null";

/// A file and its includes read whole: the assignments in Xcode's order, and a line for each include skipped as a
/// cycle, which Xcode skips with a warning.
#[derive(Debug, Default)]
pub(super) struct Read {
    pub(super) assignments: Vec<Assignment>,
    pub(super) notes: Vec<String>,
}

/// Reads `path` and every file it includes. A relative include is looked for in the including file's folder, then in
/// the folder of each file that included that one, nearest first, then in `search` (Xcode's project folder); a name
/// without an extension may name `<name>.xcconfig`; `<DEVELOPER_DIR>` is `developer_dir`. An error names the file:
/// one that cannot be read, an include not found, a line Xcode calls an error (each fails the build in Xcode too), or a
/// read past `MAX_DEPTH`, `MAX_BYTES` or `MAX_FILES`.
pub(super) fn read(path: &Path, search: &Path, developer_dir: &Path) -> Result<Read, String> {
    let mut r = Reader {
        search,
        developer_dir,
        bytes: 0,
        files: 0,
        cycles: 0,
        open: Vec::new(),
        out: Read::default(),
    };
    r.file(path)?;
    if r.cycles > MAX_NOTES {
        let more = r.cycles - MAX_NOTES;
        r.out
            .notes
            .push(format!("{more} more includes make a cycle and are skipped"));
    }
    Ok(r.out)
}

/// The assignments as one xcconfig that Xcode reads back to the same ones: one a line, its conditions as read, and
/// its value then `;`, since Xcode drops one trailing `;` and a value may end in one. The values only continuation
/// lines make, which a line of their own would read otherwise, evaluate the same through `$()`, which expands to
/// nothing: a space Xcode trims at either end gets a `$()` beside it, and a value ending in `\\` is a continuation
/// after `$()` that the next, empty line ends (a `$()` after it would be escaped). No path is written, as a path may
/// hold a line break.
pub(super) fn render(assignments: &[Assignment]) -> String {
    let mut s = String::from(
        "// draftvm-cache: the agent's -xcconfig with its includes in place and the settings the build owns removed\n",
    );
    let trimmed = |c: char| u8::try_from(c).is_ok_and(is_space);
    let empty = |yes: bool| if yes { "$()" } else { "" };
    for a in assignments {
        s.push_str(&a.name);
        for (p, v) in &a.conditions {
            s.push_str(&format!("[{p}={v}]"));
        }
        let v = &a.value;
        if v.ends_with('\\') {
            s.push_str(&format!(" = $(){v} \\\n\n"));
        } else {
            let (head, tail) = (empty(v.starts_with(trimmed)), empty(v.ends_with(trimmed)));
            s.push_str(&format!(" = {head}{v}{tail};\n"));
        }
    }
    s
}

struct Reader<'a> {
    search: &'a Path,
    developer_dir: &'a Path,
    bytes: usize,
    files: usize,
    cycles: usize,
    /// The files being read, outermost first: each as named, for its folder, and resolved, for a cycle.
    open: Vec<(PathBuf, PathBuf)>,
    out: Read,
}

impl Reader<'_> {
    fn file(&mut self, path: &Path) -> Result<(), String> {
        if self.open.len() == MAX_DEPTH {
            return Err(format!(
                "{}: the includes nest deeper than {MAX_DEPTH} files",
                path.display()
            ));
        }
        self.files += 1;
        if self.files > MAX_FILES {
            return Err(format!(
                "{}: with its includes it reads more than {MAX_FILES} files",
                path.display()
            ));
        }
        let bytes =
            read_file(path).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        self.bytes += bytes.len();
        if self.bytes > MAX_BYTES {
            return Err(format!(
                "{}: with its includes it passes {} MiB",
                path.display(),
                MAX_BYTES >> 20
            ));
        }
        let lines = parse(&bytes).map_err(|e| format!("{} {e}", path.display()))?;
        self.open.push((path.to_path_buf(), resolved(path)));
        for line in lines {
            match line {
                Line::Assign(a) => self.out.assignments.push(a),
                Line::Include {
                    name,
                    optional,
                    line,
                } => self.include(path, &name, optional, line)?,
            }
        }
        self.open.pop();
        Ok(())
    }

    /// Xcode's order: not found, then a cycle (skipped), then a file that does not exist; `optional` excuses only the
    /// file not being there.
    fn include(
        &mut self,
        from: &Path,
        name: &str,
        optional: bool,
        line: usize,
    ) -> Result<(), String> {
        let at = format!("{} line {line}", from.display());
        let missing = |what: &str| {
            if optional {
                Ok(())
            } else {
                Err(format!("{at}: {what} '{name}'"))
            }
        };
        let Some(path) = self.find(name) else {
            return missing("could not find the included file");
        };
        let real = resolved(&path);
        if self.open.iter().any(|(_, r)| *r == real) {
            self.cycles += 1;
            if self.cycles <= MAX_NOTES {
                self.out.notes.push(format!(
                    "{at}: the #include of '{name}' makes a cycle and is skipped, as Xcode skips it"
                ));
            }
            return Ok(());
        }
        if !path.exists() {
            return missing("the included file does not exist:");
        }
        self.file(&path)
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        let name = if name.starts_with("<DEVELOPER_DIR>") {
            name.replace("<DEVELOPER_DIR>", &self.developer_dir.display().to_string())
        } else {
            name.to_string()
        };
        let path = PathBuf::from(&name);
        // Xcode's extension is what follows the last dot of the last part, a leading one too (`.base` has `base`, so
        // `#include ".base"` never reads `.base.xcconfig`), where `Path::extension` has none.
        let last = path.file_name().map(|f| f.to_string_lossy().into_owned());
        let bare = last.is_none_or(|f| f.rfind('.').is_none_or(|i| i + 1 == f.len()));
        let with_ext = PathBuf::from(format!("{name}.xcconfig"));
        if path.is_absolute() {
            let ext = !path.exists() && bare && with_ext.exists();
            return Some(if ext { with_ext } else { path });
        }
        let folders = self.open.iter().rev().filter_map(|(p, _)| p.parent());
        folders.chain([self.search]).find_map(|d| {
            [Some(d.join(&path)), bare.then(|| d.join(&with_ext))]
                .into_iter()
                .flatten()
                .find(|p| p.exists())
        })
    }
}

/// At most `MAX_BYTES + 1` bytes of the regular file at `path`, so one past the budget shows: opened without waiting,
/// so a FIFO the agent names cannot hold the build, then refused as no regular file, as a device or a folder is.
fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    if resolved(path) == Path::new(DEV_NULL) {
        return Ok(Vec::new()); // Xcode reads it as an empty file and builds
    }
    let f = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `p` with its links resolved, else as named, as Xcode compares two includes.
fn resolved(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_read;
