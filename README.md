<p align="center"><img src="assets/icon.svg" width="96" alt=""></p>
<h1 align="center">draftvm-cache</h1>
<p align="center">A local build cache for iOS and Android apps. One small Rust program serves both Xcode and Gradle.</p>

Clean builds, fresh checkouts and git worktrees repeat work your machine has already done. `draftvm-cache` keeps the results on your disk and gives them back:

- **Xcode:** compiled Swift, Objective-C and C files are reused across checkouts and worktrees. Swift needs Xcode 27 for this; on Xcode 26 it is reused only in the same folder.
- **Finished apps:** when nothing that affects the native build changed, the finished app goes straight to your simulator, with no build to wait for. For a React Native app, JavaScript edits don't count as a change.
- **Android:** Gradle uses it as an ordinary HTTP build cache.

Everything stays on your machine. There is no account and no server to set up.

## Numbers

A fresh checkout of an app this Mac has already built once (M5 Pro, median of 4 runs):

| App | Xcode's own cache | draftvm-cache |
|---|---:|---:|
| Bare React Native app | 120.1 s | **1.4 s** |
| NetNewsWire (Swift) | 18.5 s | **1.7 s** |

Both get there because the finished app is reused, which needs `--device` (see [iOS](#ios)). On Android, a second clean build of a React Native app took 174 s instead of 207 s (3 runs on a shared ARM64 Linux machine, so treat it as a rough figure).

**Where it doesn't help:** the very first build is slower, because it fills the cache (22.4 s instead of 13.9 s for one Swift app). A one-line Swift edit in a checkout that is already built is also a little slower than plain Xcode (4.9 s instead of 4.3 s for NetNewsWire). And after a new lane's build of a Swift app comes whole from the cache, its first Swift edit builds the edited target again: 8.5 s instead of 6.3 s on IceCubesApp (4 runs, measured after the move); Xcode's own cache pays it too, 7.4 s against 5.7 s with none.

These were measured just before this code moved to its own repository.

## Install

You need Rust and a C compiler. For iOS you also need a Mac with Xcode 26 or later.

```sh
git clone https://github.com/DraftVM/draftvm-cache
cd draftvm-cache
cargo install --locked --path crates/cli
```

## iOS

Start the cache, once per Xcode version, and leave it running:

```sh
export DEVELOPER_DIR=$(xcode-select -p)
XCODE=$(xcodebuild -version | awk '/Build version/ {print $3}')
(umask 077; mkdir -p ~/.draftvm/cache)

draftvm-cache cas --root ~/.draftvm/cache --xcode-build $XCODE --socket ~/.draftvm/cas-$XCODE.sock
```

In another terminal, build through it and start the app on a booted simulator (`xcrun simctl list devices booted` shows its id). Arguments after `--` go to `xcodebuild`:

```sh
export DEVELOPER_DIR=$(xcode-select -p)
draftvm-cache build --workspace ios/MyApp.xcworkspace --scheme MyApp --device <simulator id> -- -quiet
```

If the cache isn't running, the build still works, just without it.

- **To reuse finished apps** you need `--device`, a git checkout, and a `Debug` build with its packages and pods installed. After a reused app starts, a normal build runs in the background so your next native edit is quick.
- **Worktrees:** give each its own `--lane <name>` to build them at the same time. Without it they share one build folder and wait for each other. A lane also keeps its own Swift package checkouts, so its first build fetches them.
- **Simulator only:** builds are arm64 and signed ad hoc, with no certificate, so this isn't for release archives. An app keeps its entitlements: its app groups and keychain groups work as in a plain Xcode build.
- **Swift packages:** commit an up-to-date `Package.resolved`. The build uses exactly those versions. Without the file the build still runs, with the versions Xcode chooses, and its app isn't stored for reuse.

## Android

Make a secret, then start the cache for Gradle:

```sh
(umask 077; mkdir -p ~/.draftvm/cache; openssl rand -hex 32 > ~/.draftvm/gradle-secret)

draftvm-cache cas --root ~/.draftvm/cache --xcode-build gradle --socket ~/.draftvm/cas-gradle.sock \
  --gradle-listen 127.0.0.1:5071 --gradle-secret ~/.draftvm/gradle-secret
```

Add it to `settings.gradle.kts`. The two names after `/cache/` are yours to choose; change the second one when you change your Android Gradle Plugin version:

```kotlin
buildCache {
    remote<HttpBuildCache> {
        url = uri("http://127.0.0.1:5071/cache/my-app/agp-9/")
        isAllowInsecureProtocol = true // loopback only
        isPush = true
        credentials {
            username = "draftvm"
            password = System.getenv("DRAFTVM_GRADLE_CACHE_SECRET")
        }
    }
}
```

```sh
export DRAFTVM_GRADLE_CACHE_SECRET=$(cat ~/.draftvm/gradle-secret)
./gradlew assembleDebug --build-cache
```

This part runs on macOS and Linux.

## Good to know

- **Disk:** the compile and Gradle stores together use up to 40% of the disk, then drop the oldest entries. Set a limit in bytes with `--store-bytes`. Finished apps have their own limit of 10 GB. Kept build folders (`derived`, `plugin`, `modules`, `spm` and `repo` under `~/.draftvm/cache`) have none: delete them when you need the space and no build is running.
- **Is it working?** `draftvm-cache cas-stats --socket ~/.draftvm/cas-$XCODE.sock` prints what's stored and served.
- **Start over:** stop the cache and delete `~/.draftvm/cache`.
- **One machine:** it doesn't share results between machines.
- **Something looks wrong?** Ask your coding agent to use the repo's [debug-cache](.claude/skills/debug-cache/SKILL.md) skill, or look the message up in its [list of reasons](.claude/skills/debug-cache/REASONS.md). See also [CONTRIBUTING.md](CONTRIBUTING.md).

## Keeping up with Xcode

Apple changes how builds work from one Xcode release to the next, and much of it isn't documented. A cache that ignores this gets slower, or stops finding its results.

We build on Xcode every day, so we follow these changes closely: we test new releases, look into what changed and update the cache. Did a new Xcode version break something or slow it down for you? [Open an issue](https://github.com/DraftVM/draftvm-cache/issues) with your Xcode version and the output of `cas-stats`.

## License

[Apache-2.0](LICENSE). Made by [DraftVM](https://draftvm.com).

Xcode, Swift and iOS are trademarks of Apple Inc. Android and Gradle are trademarks of their respective owners. This project isn't affiliated with them.
