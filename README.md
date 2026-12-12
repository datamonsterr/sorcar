# sorcar

A Rust + [GPUI](https://gpui.rs) port of [Orca](https://github.com/stablyai/orca), the multi-agent
IDE. Agent work is delegated through [SO](https://github.com/datamonsterr/so) across many accounts.
See [CONTEXT.md](CONTEXT.md) for terms and scope, and [docs/adr/](docs/adr/) for decisions.

## The gate

```sh
cargo xtask ci             # the full gate: the same command locally and in CI
cargo xtask ci --fast      # what pre-push runs: static checks, clippy, tests of changed crates
cargo xtask ci --list      # the steps; select with --only a,b / --skip a,b
cargo xtask install-hooks  # fast gate before every `git push`, build cleanup after merge/checkout
```

`cargo xtask ci` checks that build output is not in a temp dir and that the CI workflows and
nextest configuration follow their rules (`ci-policy`), then runs fmt, the 600-line file cap, the
gpui layering check, clippy (host, plus Windows for the headless crates), cargo-deny, the tests
(cargo-nextest), the doctests and the feature-coverage check over [`features/*.toml`](features/).
It never stops early: every step and every test runs, and the gate ends with a summary of all
failed steps, so one run lists everything to fix. Install `cargo-deny` and `cargo-nextest` locally to run it in
full. On Linux, gpui needs the system libraries listed in [the CI workflow](.github/workflows/ci.yml).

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

## Reference clones (read-only)

- Orca: `~/dev/sorcar/refs/orca`
- SO: `~/dev/sorcar/refs/so`
- rust-anything: `~/dev/sorcar/refs/rust-anything`
