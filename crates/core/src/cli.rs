//! The build cache's verbs behind one entry: `cas`, `cas-stats` and `build`, given what the binary that
//! carries them chooses.

pub mod args;
mod build;
mod cas;
mod cas_stats;
mod fill_behind;
pub mod signals;
pub mod token;

use crate::service::Service;
use std::convert::Infallible;
use std::error::Error;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

/// What a binary passes to the verbs: the choices that are its host's, not the cache's.
pub struct Program<'a> {
    /// The word in each usage line, the binary's name.
    pub name: &'a str,
    /// The path where another user's file refuses a `build` and one's own turns app reuse off (`build::envfile`); None
    /// checks none.
    pub envfile: Option<&'a str>,
    /// What the caller runs beside the `cas` service for as long as it serves, if anything.
    pub beside: Option<Beside>,
}

impl Program<'_> {
    /// The envfile's path, as the build cache holds it: the caller's, or none.
    pub(crate) fn envfile_path(&self) -> Option<std::path::PathBuf> {
        self.envfile.map(std::path::PathBuf::from)
    }
}

/// A refusal's second line: `usage: <the binary's name> <the verb's usage>`.
fn usage(name: &str, verb_usage: &str) -> String {
    format!("usage: {name} {verb_usage}")
}

/// Work beside the `cas` service, given the service, the cache root and the Xcode build it serves; it never ends.
pub type Beside =
    fn(&Arc<Service>, &Path, &str) -> Pin<Box<dyn Future<Output = Infallible> + Send>>;

/// The verb `argv` names run, true when it passed; None when `argv` names no verb, which the caller answers itself. A
/// verb owns the process while it runs: `build` blocks SIGTERM, SIGINT and SIGHUP in the calling thread and a stop
/// exits the process, and `cas` serves until a SIGTERM or SIGINT, which it takes as its own stop.
pub fn run(p: &Program<'_>, argv: &[String]) -> Option<Result<bool, Box<dyn Error>>> {
    let rest = argv.get(1..).unwrap_or_default();
    Some(match argv.first()?.as_str() {
        "cas" => cas::main(p, rest).map(|()| true),
        "cas-stats" => cas_stats::main(p.name, rest).map(|()| true),
        "build" => build::main(p, rest),
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) const PROGRAM: Program<'static> = Program {
    name: "draftvm-cache",
    envfile: Some("/private/tmp/envfile"),
    beside: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Each word reaches its own verb, seen by that verb's first refusal and usage line under the
    /// caller's name, and any other word, or none, is the caller's.
    #[test]
    fn each_word_reaches_its_verb_and_any_other_is_the_callers() {
        let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let x = Program {
            name: "x",
            ..PROGRAM
        };
        for (word, first) in [
            (
                "cas",
                "exactly one of --socket and --launchd-socket\nusage: x cas --root ",
            ),
            (
                "cas-stats",
                "--socket is missing\nusage: x cas-stats --socket ",
            ),
            (
                "build",
                "exactly one of --project and --workspace\nusage: x build (--project ",
            ),
        ] {
            let e = run(&x, &argv(&[word])).unwrap().unwrap_err().to_string();
            assert!(e.starts_with(first), "{word}: {e}");
        }
        assert!(run(&x, &argv(&["--dev"])).is_none());
        assert!(run(&x, &[]).is_none());
    }

    /// The caller's envfile path is the one the build cache checks, and none checks none: never the host's path in
    /// its place, which no test may plant a file at.
    #[test]
    fn the_envfile_checked_is_the_callers_or_none() {
        let none = Program {
            envfile: None,
            ..PROGRAM
        };
        let own = Program {
            envfile: Some("/e"),
            ..PROGRAM
        };
        assert_eq!(
            (none.envfile_path(), own.envfile_path()),
            (None, Some("/e".into()))
        );
    }
}
