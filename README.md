# sorcar

Sorcar is an Orca-inspired native Rust + GPUI multi-agent IDE. Its final state adopts and extends
the SO engine for interactive agent work across accounts and machines. The desktop brings together
workspaces, persistent terminals, git and editing, with automatic remote project setup, encrypted
account sync, remote Artifacts and Design Canvas, and declarative and TypeScript SDK plugins.
[Orca](https://github.com/stablyai/orca) · [GPUI](https://gpui.rs) · [SO](https://github.com/datamonsterr/so)

[Final State Acceptance Criteria](docs/AC.md) · [Engine decision](docs/adr/0006-final-state-and-engine.md)
· [Project context](CONTEXT.md) · [Architecture decisions](docs/adr/)

## The gate

```sh
cargo xtask ci             # the full gate: the same command locally and in CI
cargo xtask ci --fast      # what pre-push runs: static checks, clippy, tests of changed crates
cargo xtask ci --list      # the steps; select with --only a,b / --skip a,b
cargo xtask install-hooks  # fast gate before every `git push`, build cleanup after merge/checkout
```

The gate runs these steps in this order (generated from `cargo xtask ci --list`; a test keeps
this list equal to the code):

<!-- gate-steps -->
build-env, ci-policy, fmt, lint-size, layering, theme, components, ui-blocking, runtime-builder, errors, struct-size, dup-types, typed-ids, spawn, sql, allow-attrs, manifest, doc-refs, rules, test-layout, flaky, clippy, clippy-windows, deny, test, doctest, features, test-report
<!-- /gate-steps -->

Every step and every test runs, and the gate ends with a summary of all failed steps, so one run
lists everything to fix. Install `cargo-deny` and `cargo-nextest` locally to run it in full. On
Linux, gpui needs the system libraries listed in [the CI workflow](.github/workflows/ci.yml).
Each prose rule and the check that enforces it is listed in [docs/rules.toml](docs/rules.toml).

CI ([`ci.yml`](.github/workflows/ci.yml)) splits the gate into jobs that start together:
`lint` and `test (ubuntu)` on every pull request, macOS and Windows tests once a pull request is
ready for review, all of them again on the merge gate. Failed steps and failing tests are listed
in each job's summary. `ci-ok` waits for every job and is the one required check on `main`; on a
pull request that only changes prose (`*.md` at the root, `features/*.md`, `docs/adr/`) the
`changes` job skips the build jobs and `ci-ok` passes.

Run the app with `cargo run -p sorcar-app`.

## Build cache and cleanup

Builds go through [sccache](https://github.com/mozilla/sccache) (`.cargo/config.toml`), so every
worktree shares compiled dependencies: install it with `mise use -g sccache`. Keep the default
`target/`; never point `CARGO_TARGET_DIR` at `/tmp`.

```sh
cargo xtask clean-builds --dry-run   # idle (6 h) worktree targets, shared caches over 40 GB
cargo xtask install-cleanup-timer    # hourly systemd user timer (Linux)
```

See [ADR-0003](docs/adr/0003-build-cache-and-cleanup.md).

## Reference clones (read-only) <!-- not a rule -->

- Orca: `~/dev/sorcar/refs/orca`
- SO: `~/dev/sorcar/refs/so`
- rust-anything: `~/dev/sorcar/refs/rust-anything`
