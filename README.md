# sorcar

A Rust + [GPUI](https://gpui.rs) port of [Orca](https://github.com/stablyai/orca), the multi-agent
IDE. Agent work is delegated through [SO](https://github.com/datamonsterr/so) across many accounts.
See [CONTEXT.md](CONTEXT.md) for terms and scope, and [docs/adr/](docs/adr/) for decisions.

## The gate

```sh
cargo xtask ci             # the single gate: the same command locally and in CI
cargo xtask install-hooks  # run it before every `git push`
```

`cargo xtask ci` runs fmt, clippy, cargo-deny, the tests (cargo-nextest), the feature-coverage
check over [`features/*.toml`](features/), the 600-line file cap and the gpui layering check, and
stops at the first failure. Install `cargo-deny` and `cargo-nextest` locally to run it in full.
On Linux, gpui needs the system libraries listed in [the CI workflow](.github/workflows/ci.yml).

Run the app with `cargo run -p sorcar-app`.

## Reference clones (read-only)

- Orca: `/home/dat/dev/sorcar/refs/orca`
- SO: `/home/dat/dev/sorcar/refs/so`
- rust-anything: `/home/dat/dev/sorcar/refs/rust-anything`
