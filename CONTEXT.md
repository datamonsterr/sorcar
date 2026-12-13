# sorcar

Sorcar is an Orca-inspired native Rust + GPUI multi-agent IDE. The project will adopt and extend
the SO engine in its Rust workspace to make agent work interactive across accounts and machines.
[Final State Acceptance Criteria](docs/AC.md) · [Engine decision](docs/adr/0006-final-state-and-engine.md)

Rules are enforced by CI (`cargo xtask ci`), not by prose. If a rule matters, it is a check.

## Terms

- **Orca** is the TypeScript/Electron reference for desktop ergonomics and selected behaviour. The reference clone is at `~/dev/sorcar/refs/orca` (read-only). <!-- not a rule -->
- **SO**: the multi-account delegation engine. Reference clone: `~/dev/sorcar/refs/so`. sorcar talks to the per-user `so daemon` through `so_supervisor::SupervisorClient` (git dependency), never by embedding a second supervisor.
  This describes the v1 integration until the engine-adoption PR lands.
- **rust-anything**: parity tool (`~/dev/sorcar/refs/rust-anything`). Used for oracle recording of headless pure-logic units ported from Orca.
- **Feature**: a user-visible behaviour with an ID such as `WS-001`, listed in `features/*.toml`. Every feature needs at least one passing test whose name starts with the lowercase ID (`ws_001_...`). `cargo xtask features` enforces this.
- **Gate**: `cargo xtask ci`. Same command locally and in CI on Linux, macOS and Windows.
- **Mesh** is the user's network of joined machines, shown in *Machines*. Sorcar can provision and dispatch work to another member, sync account data and transfer OAuth login leases across the mesh.
- **Sorcar Cloud** is the optional service for remembering devices, relaying connections and syncing end-to-end encrypted account data. Its server has zero plaintext secrets. M2 defines desktop sync and M3 extends the service for mobile.

## v1 scope

1. Workspaces + terminals: git worktrees/workspaces, tabs/splits, persistent PTY terminals.
2. Agent chat + providers: Claude/Codex/agy chat, multiple accounts, backed by SO harnesses.
3. Orchestration via SO: coordinator/worker dispatch, task DAG, ask/reply, review gate on SO runs.
4. Git/diff/editor + CLI: source control, diff viewer, simple editor, `sorcar` CLI over a JSON-RPC runtime.

The v1 baseline covers the four items above. The final state adds the adopted engine, automatic
remote project setup, encrypted sync and fenced OAuth transfer, remote-capable Artifacts and
Design Canvas, and hybrid plugins. Computer use, device emulators and ad-hoc Google, Slack, Linear
and Jira IDE integrations are outside final-state scope until chartered.

## Next milestones

M1 adopts the SO engine and extends native chat and orchestration. M2 delivers automatic remote
project setup, remote workspaces and cross-machine account sync. M3 covers mobile, M4 covers
remote-capable Artifacts and Design Canvas, M5 covers bots and automations, and M6 covers hybrid
plugins. [Roadmap](docs/adr/0004-roadmap.md)

## Decisions

See `docs/adr/`.
