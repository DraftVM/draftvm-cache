# draftvm-cache

A local build cache for Xcode and Gradle, one Rust program. `README.md` says what it does and how to run it.

## Skills

- A build is slow, wrong, `off`, `miss` or `partial`, or the cache won't start: `.claude/skills/debug-cache/SKILL.md`.
- Before you change code under `crates/`: `.claude/skills/change-cache/SKILL.md`.

## Where things are

| Path | What |
|---|---|
| `crates/cli` | The binary, and the tests that run it as a process |
| `crates/core/src/cli` | The commands: `cas` (the service), `cas-stats`, `build` |
| `crates/core/src/build` | Runs xcodebuild, reads its log, retries, prints the `pack:` and `cache:` lines |
| `crates/core/src/buildcache` | The Xcode settings a cached build gets, and the build's namespace |
| `crates/core/src/apppack` | App reuse: the key, what a build read, the stored apps |
| `crates/core/src/service` | Xcode's cache protocol over a Unix socket, `gradle/` over loopback HTTP, eviction |
| `crates/core/src/store` | Blobs and keys on disk |

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests need a Mac with Xcode. `.github/workflows/ci.yml` runs them, and the Python reference tests for the React Native rules.
