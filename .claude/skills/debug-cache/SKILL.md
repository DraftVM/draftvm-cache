---
name: debug-cache
description: Find why a build through draftvm-cache was slow, wrong, off, miss or partial, why Gradle gets no hits, or why the cache service won't start or uses too much disk.
---

# Debug the cache

A cache failure must end in a correct build. So first decide which problem you have: **slow** (the cache didn't help) or **wrong** (the app has old code). Wrong is always a bug.

## 1. Collect the facts

```sh
.claude/skills/debug-cache/diagnose.sh
```

It only reads. It prints the tool and Xcode versions, each running service with its counts, disk use per part, and the first error and every `draftvm:` line of the newest build logs. It takes `--root` when the cache isn't in `~/.draftvm/cache`.

Then run the failing build again with `--json` and keep its output. Done when you have the `pack:` line, the `cache:` line and the log path.

## 2. Read the result lines

- `pack:` is about reusing a finished app. `hit` means no xcodebuild ran.
- `cache:` is about compile steps. It is missing when `pack:` was a hit.

Look the word in brackets up in [REASONS.md](REASONS.md). It gives the cause and the fix for each one.

`miss, 0 of 0` or a low count in a folder that was built before can still be a fast build: Xcode answers from the folder's own local store without asking the service. Compare the time, not only the count.

## 3. Narrow it down

**The service.** `draftvm-cache cas-stats --socket <socket>`:

| Field | What it tells you |
|---|---|
| `rpc_p99_ms` above 8 | The disk or the machine is overloaded |
| `bad_blobs` above 0 | The disk returned damaged data. The entry was dropped and will be rebuilt |
| `refused_puts` rising | An entry named a file already evicted. It costs a recompile, never a wrong build |
| `unsupported_calls`, `save_path_refusals` rising | Xcode's plugin changed, or its local store can't be read |
| `clone_fallbacks` above 0 | Files were copied, not cloned: the cache isn't on APFS |
| `gradle_unauthorized` rising | The build has no secret, or the wrong one |
| `gradle_refused` rising | The URL isn't `/cache/<app>/<version>/`, or an upload was cut short |

Counts start again when the service restarts.

**The build log**, `draftvm-build.log` in the kept build folder. `--json` prints its path. Find the first `error:`, then every line starting `draftvm:`. Those say when the tool ran the build again and why.

**Two checkouts that should share but don't.** The settings must be the same: Xcode version, scheme, configuration, destination, arguments after `--`, and relevant environment variables. For app reuse, compare the input lists of the two keys:

```sh
A=~/.draftvm/cache/apps
head -1 "$A"/keys/<key>     # its `inputs` value names a file in blobs/
diff <(cat "$A"/blobs/<inputs 1>) <(cat "$A"/blobs/<inputs 2>)
```

**A wrong app.** Run once with `--build always` and `--device`, then once with `--cache off`. If only the cached build is wrong, keep the cache folder: it is the evidence. Report it before you delete anything.

Done when you can name the first line or file that differs from what you expected, not just a likely cause.

## 4. Prove it

Use a new cache folder, so the real cache is not touched. Run the first command in its own terminal:

```sh
mkdir -p ~/.dvc-debug/cache
draftvm-cache cas --root ~/.dvc-debug/cache --xcode-build "$XCODE" --socket ~/.dvc-debug/cas.sock --log ~/.dvc-debug/cas.log
draftvm-cache build ... --root ~/.dvc-debug/cache --socket ~/.dvc-debug/cas.sock --json
```

Build twice with a different `--lane` each time. The second build should be a `hit`. Make one change, build again, and check the result matches your explanation.

If the code is at fault, write the failing test first, following `.claude/skills/change-cache/SKILL.md`.
