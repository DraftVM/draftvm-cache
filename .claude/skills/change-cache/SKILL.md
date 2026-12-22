---
name: change-cache
description: Change the code under crates/ without breaking the cache's promises. Read before fixing a bug, adding a feature or changing a test here.
---

# Change the cache

## What must stay true

1. **A cached build gives the same app as an uncached one.** When something is in doubt, build. A missed hit costs time; a false hit runs the wrong app.
2. **Every cache failure ends in a correct build.** The service may be down, slow, killed or damaged, and the build still passes or fails on its own merits.
3. **An entry is whole or absent.** Files are written under a temporary name, hashed, then linked into place. The first value for a key stays.
4. **The size limit holds.** Whatever is stored must be evictable. Keep no list that protects entries without a way for them to leave it.
5. **A build never uses the network.** The service listens on a Unix socket, and on loopback for Gradle, behind a secret.
6. **A build is never slowed to do housekeeping.** Hashing and eviction run in the background.

## Before you write code

- Read the doc comment at the top of the module. It says what the module promises and why.
- Changing what a key covers, or a stored format: raise its version string (`VERSION` in `apppack/key.rs`), so old entries are never misread.
- Adding an Xcode setting: add it to the table in `buildcache/env.rs` and to that table's test.
- Changing a React Native rule: change `testdata/apppack/reference/*.py` and the Rust port together, then regenerate the golden files with `golden.py`.
- Starting a process: go through `one_spawn`. Clippy rejects the direct calls, and the module says why.

## Tests

- Write the failing test first, and see it fail for the reason you expect.
- Put it beside the code. Use `crates/cli/tests` only when it needs the real binary.
- For a race, plant a pause (`store/pause.rs`, `build/pack/pause.rs`) and hold it. Wait on a condition, never on a fixed time a slow machine can miss.
- Test the failure too: killed halfway, disk full, file gone, damaged bytes.

Run the checks in `AGENTS.md`. Then try the real thing: start a service on a new cache folder and build one app from two checkouts, as step 4 of `.claude/skills/debug-cache/SKILL.md` shows. Done when the second build is a `hit` and all checks pass.

## With the change

- A new status or reason gets its row in `.claude/skills/debug-cache/REASONS.md`.
- A changed command or flag gets its line in `README.md`.
- A claim about speed comes with the numbers, the machine, and the number of runs.
