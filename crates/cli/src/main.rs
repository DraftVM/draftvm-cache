use draftvm_cache_core::build::envfile::ENVFILE;
use draftvm_cache_core::cli::{run, Program};

/// The package's name: this binary's, and the word its usage lines and its errors start with.
const NAME: &str = env!("CARGO_PKG_NAME");

const PROGRAM: Program<'static> = Program {
    name: NAME,
    envfile: Some(ENVFILE),
    beside: None,
};

const HELP: &str = "A local build cache for Xcode and Gradle.

  cas        run the cache; leave it running
  build      run xcodebuild through the cache
  cas-stats  print what the cache holds and has served

A command without its arguments prints how to use it.
https://github.com/DraftVM/draftvm-cache";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some("--help" | "-h" | "help") => return println!("{NAME}: {HELP}"),
        Some("--version" | "-V") => return println!("{NAME} {}", env!("CARGO_PKG_VERSION")),
        _ => {}
    }
    let passed = run(&PROGRAM, &argv)
        .unwrap_or_else(|| Err("want cas, cas-stats or build; --help says more".into()));
    match passed {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("{NAME}: {e}");
            std::process::exit(1);
        }
    }
}
