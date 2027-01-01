# Changelog

What changed in each release. Versions follow [semantic versioning](https://semver.org): until 1.0, a minor version may change a command's arguments or a stored format, and says so here.

## [0.1.0] - 2027-01-01

The first release.

- **Xcode:** compiled Swift, Objective-C and C files are reused across checkouts and git worktrees, through Xcode's own cache plugin protocol (`cas`, `build`). Swift needs Xcode 27 for this.
- **Finished apps:** a build whose native inputs did not change installs the stored app on the simulator with no build (`build --device`). For a React Native app, JavaScript edits do not count as a change.
- **Worktrees:** `build --lane <name>` gives each its own build folder, so they build at the same time.
- **Android:** Gradle's HTTP build cache, on loopback behind a secret (`cas --gradle-listen`).
- **Releases:** archives for Apple silicon Macs and for Linux on arm64 and x86-64 (glibc 2.34 or newer: Ubuntu 22.04, Debian 12, RHEL 9), with checksums and a build provenance attestation. Each archive carries the licences of the crates built into it, in `THIRD-PARTY-LICENSES`. The Mac binary is not yet signed with a Developer ID or notarized: a copy downloaded with a browser is quarantined by macOS, and one installed with Homebrew or `curl` is not.
