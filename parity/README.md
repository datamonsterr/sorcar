# Oracle parity recordings

Features marked `parity = "oracle"` port pure logic from Orca. Each one is proven by a
recording of Orca's TypeScript made with [rust-anything](https://github.com/erkamyaman/rust-anything)
and a replay test in the owning crate (QUAL-045, QUAL-046).

## Layout

- `orca.lock`: the Orca commit, node, pnpm and rust-anything versions recordings are made with.
- `<ID>/unit.json`: the Orca files and exports recorded: `{"units": [{"unit": "src/...ts", "exports": ["fn"]}]}`.
- `<ID>/driver.ts` (optional): when a feature is a sequence of calls (a layout built by several
  commands, a task DAG), a thin driver exports one function that runs the sequence through
  Orca's own code and returns the outcome. List it in `unit.json` as `"unit": "driver.ts"`;
  `record.sh` copies it into the Orca checkout as `.sorcar-parity/<ID>/driver.ts`, so it imports
  Orca with `../../src/...`, and removes it after recording. A driver holds no logic of its own.
- `<ID>/inputs.jsonl`: the calls to record, one `{"fn": name, "args": [...]}` per line
  (values JSON cannot hold use rust-anything's markers, e.g. `{"$undefined": true}`).
- `<ID>/cases.jsonl`: the recording. One call per line: `{"fn", "args", "ok": result}` or
  `{"fn", "args", "error": message, "error_type": class}`, plus `unit` and `from`.
- `<ID>/known-diffs.txt` (optional): recorded cases the port answers differently on purpose,
  one `<case number> <reason>` per line. The replay test fails if such a case starts to match.

## Record

```sh
npm i -g rust-anything@$(sed -n 's/^rust_anything=//p' parity/orca.lock)
parity/record.sh GIT-004            # re-record one feature (clones Orca automatically)
# TERM-010/022 drivers import @xterm/headless; ORCH-002/003/011/022 resolve
# @orca/process-host's dist exports. In the Orca checkout, run setup before checking:
#   pnpm install --frozen-lockfile --ignore-scripts
#   pnpm --filter @orca/process-host build
ORCA_DIR=~/orca-at-lock parity/record.sh --check   # fail on any drift
```

`record.sh` writes the `rust-anything.json` that `rust-anything bridge` would write (the
bridge's whole-repo analysis takes minutes and is not needed to record), runs
`rust-anything record --inputs inputs.jsonl --count 0` with `TZ=UTC` and `LANG=C.UTF-8`,
and rewrites absolute paths so the file is the same on every machine.

## Replay

Each feature has a test `<id>_oracle_replay_*` in the owning crate (for example
`crates/sorcar-git/tests/it/git_004_oracle_replay.rs`). It reads `cases.jsonl` with
`include_str!`, calls the Rust port for every case, and compares results. It needs no node,
so it runs in the normal `cargo xtask ci` gate. The CI job `.github/workflows/parity.yml`
re-records with node and fails when a committed recording no longer matches Orca.
