# Releasing sorcar

Decisions: [ADR-0005](adr/0005-release-pipeline.md). Every rule below is checked by
`cargo xtask release-check --config` and its unit tests (QUAL-060..068).

1. Merge PRs with Conventional Commit titles (squash merge). Install the hooks once with
   `cargo xtask install-hooks` so `commit-msg` checks local commits.
2. On each push to main, `release-plz.yml` opens or updates the PR `chore: release vX.Y.Z`. That PR
   bumps `[workspace.package] version` and updates `CHANGELOG.md`. Edit the changelog in that PR if
   needed.
3. Merge the release PR. `release-plz.yml` tags `vX.Y.Z`, creates a draft GitHub Release with the
   changelog section, and starts `release.yml` on the tag.
4. `release.yml` builds the dist archives, installers and checksums, plus the desktop bundles
   (`release-bundles.yml`). It checks the tag (`release-check.yml`), uploads everything to the draft
   and publishes it.

Dry runs: `release-dry-run.yml` runs on PRs that touch the release config. A full build without
publishing is `gh workflow run release.yml --ref <branch>`. Locally:
`dist plan`, `release-plz update` (in a scratch clone), and `cargo xtask release-check --config`.
