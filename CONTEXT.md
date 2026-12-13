# sorcar

Rust + GPUI port of Orca (stablyai/orca) that delegates agent work through SO (datamonsterr/so) across many accounts.

Rules are enforced by CI (`cargo xtask ci`), not by prose. If a rule matters, it is a check.

## Terms

- **Orca**: the TypeScript/Electron app being ported. Reference clone: `~/dev/sorcar/refs/orca` (read-only). <!-- not a rule -->
- **SO**: the multi-account delegation engine. Reference clone: `~/dev/sorcar/refs/so`. sorcar talks to the per-user `so daemon` through `so_supervisor::SupervisorClient` (git dependency), never by embedding a second supervisor.
- **rust-anything**: parity tool (`~/dev/sorcar/refs/rust-anything`). Used for oracle recording of headless pure-logic units ported from Orca.
- **Feature**: a user-visible behaviour with an ID such as `WS-001`, listed in `features/*.toml`. Every feature needs at least one passing test whose name starts with the lowercase ID (`ws_001_...`). `cargo xtask features` enforces this.
- **Gate**: `cargo xtask ci`. Same command locally and in CI on Linux, macOS and Windows.
- **Mesh**: SO's group of machines joined with `so invite` / `so join` (SO PR #152). sorcar calls it *Machines*; runs and account logins move between machines through it.
- **Sorcar cloud**: optional sorcar service that remembers a user's mesh and devices, backs up account definitions end-to-end encrypted, and relays connections. Planned in M1, extended for mobile in M3.

## v1 scope

1. Workspaces + terminals: git worktrees/workspaces, tabs/splits, persistent PTY terminals.
2. Agent chat + providers: Claude/Codex/agy chat, multiple accounts, backed by SO harnesses.
3. Orchestration via SO: coordinator/worker dispatch, task DAG, ask/reply, review gate on SO runs.
4. Git/diff/editor + CLI: source control, diff viewer, simple editor, `sorcar` CLI over a JSON-RPC runtime.

Out of v1: mobile, cloud relay, embedded Chromium browser pane, plugins, bots, automations, computer use, emulators, Google/Slack/Linear/Jira integrations.

## Next milestones

M1 chat and orchestration experience (Orca chat fidelity + SO accounts, router, agent tree, timeline, machines via the SO mesh and optional sorcar cloud), M2 remote workspaces over the mesh, M3 mobile (Android, then iOS) through sorcar cloud, M4 browser pane + artifacts + design canvas, M5 bots + automations. See `docs/adr/0004-roadmap.md`.

## Decisions

See `docs/adr/`.
