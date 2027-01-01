# Releasing

A release is a tag on `main`. `.github/workflows/release.yml` does the rest: it runs the tests on the tag's commit, builds an archive per target, installs them through Homebrew, and publishes them with `SHA256SUMS`, a build provenance attestation and the formula.

1. In one pull request, set `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, and give the version its section in `CHANGELOG.md`, dated the day of the tag. A section says what changed for someone who runs the program, and any argument or stored format that changed.
2. Rehearse on the merged commit with a prerelease tag: `git tag v0.2.0-rc.1 && git push origin v0.2.0-rc.1`. It publishes a prerelease; install its archive and run it.
3. Tag the same commit `v0.2.0` and push the tag.
4. Copy the release's `draftvm-cache.rb` to `Formula/` in [DraftVM/homebrew-tap](https://github.com/DraftVM/homebrew-tap), then run `brew install draftvm/tap/draftvm-cache` on a Mac.

To check a downloaded archive against the build that made it:

```sh
gh attestation verify draftvm-cache-0.2.0-aarch64-apple-darwin.tar.gz --repo DraftVM/draftvm-cache
```

A tag is refused unless it is `v<Cargo.toml's version>`, with `-<letters, digits, dots, hyphens>` after it for a prerelease, and unless its commit is on `main`. Those checks are steps of the workflow in the tagged commit, so they catch a mistaken tag, not a hostile one. Three settings of the repository, set before the first tag, do the rest: a ruleset lets only maintainers create `v*` tags; a required reviewer on the `release` environment holds the publish job of a workflow that still names that environment; and immutable releases keep a published release's files from being replaced. None of them stops a maintainer, or someone with a maintainer's credentials. A published tag is never moved: a mistake gets the next version.
