# Every reason, its cause and its fix

The names live in `Reason` (`crates/core/src/buildcache.rs`), `PackOff` and `Miss` (`crates/core/src/apppack.rs`) and `Why` (`crates/core/src/build/pack/report.rs`).

## `cache: off (<reason>)`

| Reason | Cause | Fix |
|---|---|---|
| `service_down` | Nothing answered on the socket | Start `cas`. Check the socket path has this Xcode's build number |
| `xcode_mismatch` | The service was started for another Xcode | Run one service per Xcode, each with its own `--xcode-build` and `--socket` |
| `counts_unavailable` | The service stopped answering before or after the build | Read the service's log. The build itself ran |
| `cache_off_requested` | `--cache off` | None needed |
| `bad_app` | `--app` isn't a plain name | Use letters, digits, `.`, `_`, `-`, not starting with `_` |
| `args_refused` | The last argument after `--` needs a value | Complete the argument. No build ran |
| `xcconfig_refused` | The `-xcconfig` file can't be read as Xcode reads it | The message names the file and line. No build ran |
| `envfile_refused` | `/private/tmp/envfile` exists and isn't a plain file of yours alone: another user's, a folder or link, writable by others, or with a second name. react-native-config would read it | Find the owner with `ls -l`, remove it, and name your env file with `ENVFILE` |
| `build_failed` | The build failed before the cache was asked anything | Fix the first `error:` in the build log |
| `cas_error`, `missing_object`, `cache_poisoned`, `build_system_crashed`, `compiler_crashed` | Caching itself failed the build, so it ran again without the cache | The result is right but slow. If it repeats, report it with the log |

## `cache: miss` or `partial`

The first build under new settings is always a `miss`. After that, look for what changed: Xcode's version, a build setting, a header many files include, or a script that writes a source file with new content on every build.

## The build fails here but not in Xcode

| Error | Cause and fix |
|---|---|
| A macro or package plugin must be enabled or trusted | Trust it once in Xcode, or pass `-skipMacroValidation` or `-skipPackagePluginValidation` after `--` |
| A resolved file is out of date | `Package.resolved` is older than the project's packages. Resolve the packages in Xcode and commit it. With no such file the build runs, with the versions Xcode chooses |

## The build waits, or ends with `no build ran`

| Message | Cause and fix |
|---|---|
| `another build holds the kept tree ...; waiting up to 1800 s for it` | Another build of this build folder runs, or the background build behind a reused app, or a step that unlocks a killed build's folder before it is deleted: a build stopped or killed during that step leaves it running, and the next build waits for it. Give each worktree its own `--lane` to build at the same time |
| `another build held the kept tree ... for 1800 s; no build ran` | The wait ran out. After `what names it:` the message names up to three of the processes that name the build folder, each with its command, and gives one `kill -9` for all of them. Run it if none is a build you still want, then build again. With no `what names it:`, no process names the folder: another `draftvm-cache build` of it is between its steps. Wait for it, or stop it |
| `a stopped build's processes (...) still work in the kept tree ...; waiting for them to end` | A build that was stopped or killed left compilers, or a step that unlocks a killed build's folder, at work in the build folder. They end on their own and the build goes on. At 1800 s the build ends with `still worked in the kept tree ... at the tree's bound`: end the processes it lists, then build again |

## `pack: off (<reason>)`

| Reason | Cause | Fix |
|---|---|---|
| `no_device` | No `--device`, or that simulator isn't booted | Boot one and pass its id |
| `device` | The build is for a real device | App reuse is for simulators |
| `no_manifest` | Not a git checkout, or git can't list its files | Run the git command the message quotes |
| `no_recipe` | The app's native files can't be listed for certain | The message names the config, folder or lockfile. Often `pod install` or the package install hasn't run |
| `requested` | `--build always` | None needed |

## `pack: miss`

| Reason | Cause |
|---|---|
| `no_pack` | First build with these native files, Xcode, settings and simulator type |
| `inputs_changed` | A native file, lockfile or native setting changed. The line names it |
| `learned_changed` | A file an earlier build read, such as one in `Pods/` or `node_modules/`, changed. The line names it |
| `pack_corrupt` | A stored file was damaged or gone. The entry was deleted and is built again |
| `product_invalid`, `install_failed`, `launch_failed`, `launch_crashed`, `device_busy`, `device_error` | An app was stored but didn't start on the simulator, so it was built. The line quotes the simulator's error |

A miss on **every** build with nothing edited: a build script changes a file it also reads, or an argument or environment variable differs each time. `not packed: <why>` on the line says why the next build won't hit either. Three causes are yours to fix: your own `/private/tmp/envfile` picked the app's env file (name it with `ENVFILE` instead, and delete the file); the project has no `Package.resolved` (commit it); the scheme builds two apps (pass a scheme that builds one).

## The service won't start

| Message | Cause |
|---|---|
| `already answers` | Another service has the socket. Use that one |
| `--gradle-listen ...: Address already in use` | Another program has the port. Pick another |
| `is mode ...: a token file is 0600` | Others can read the secret. Run `chmod 600` on it |

## Disk

`--store-bytes` limits the compile and Gradle stores under `store/`. Eviction runs once a minute, only after a minute without builds, and logs `reap: ... evicted`. `apps/` has its own limit of 10 GB. `derived/`, `plugin/`, `modules/`, `spm/` and `repo/` have none. With no build running, they can be deleted: the next build is slower, not wrong.
