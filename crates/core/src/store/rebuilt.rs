//! What `Store::open` repaired, and the lines the service logs for it at start.

use std::path::PathBuf;

/// What `open` repaired, for the service's start lines.
#[derive(Debug, Default)]
pub(crate) struct Rebuilt {
    pub swept_tmp: usize,
    /// Each blob and value deleted, with why.
    pub dropped: Vec<Dropped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dropped {
    pub path: PathBuf,
    pub reason: &'static str,
}

pub(crate) const BAD_HASH: &str = "its bytes do not hash to its name";
pub(crate) const BAD_NAME: &str = "a name the store never writes";
pub(crate) const TORN: &str = "a torn value, not a whole Value";
pub(crate) const NAMES_BAD_BLOB: &str = "it names a blob that failed its hash";

/// The most drops logged one by one at start: a power loss can tear thousands of files, and twenty show the cause
/// while the count line gives the size.
pub(crate) const DROP_LINES: usize = 20;

impl Rebuilt {
    /// One log line per dropped file with its path and reason, the first `DROP_LINES`, then one count line.
    pub(crate) fn lines(&self) -> Vec<String> {
        lines(&self.dropped)
    }
}

/// The log lines for `dropped`, at start or later: one per file with its path and reason, the first `DROP_LINES`, then
/// one count line.
pub(crate) fn lines(dropped: &[Dropped]) -> Vec<String> {
    let mut out: Vec<String> = dropped
        .iter()
        .take(DROP_LINES)
        .map(|d| format!("dropped {}: {}", d.path.display(), d.reason))
        .collect();
    if dropped.len() > DROP_LINES {
        out.push(format!(
            "dropped {} more blobs and values",
            dropped.len() - DROP_LINES
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_drop_is_a_line_with_its_path_and_reason_twenty_at_most_then_a_count() {
        let d = |n: usize| Dropped {
            path: PathBuf::from(format!("/s/blobs/{n:02}")),
            reason: if n == 0 { TORN } else { BAD_HASH },
        };
        let lines = |n: usize| {
            Rebuilt {
                swept_tmp: 0,
                dropped: (0..n).map(d).collect(),
            }
            .lines()
        };
        assert_eq!(lines(0), Vec::<String>::new());
        let all = lines(20);
        assert_eq!(all.len(), 20);
        assert_eq!(
            all[0],
            "dropped /s/blobs/00: a torn value, not a whole Value"
        );
        assert_eq!(
            all[19],
            "dropped /s/blobs/19: its bytes do not hash to its name"
        );
        let capped = lines(26);
        assert_eq!(capped.len(), 21);
        assert_eq!(capped[..20], all[..]);
        assert_eq!(capped[20], "dropped 6 more blobs and values");
    }
}
