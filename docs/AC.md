# Final State Acceptance Criteria

Sorcar is an Orca-inspired native Rust + GPUI multi-agent IDE that adopts and extends the SO
engine. These criteria define the final state. The roadmap sequences delivery and the feature
catalogues hold testable scenarios. [Accepted decision](adr/0006-final-state-and-engine.md) ·
[Roadmap](adr/0004-roadmap.md)

## 1. Native desktop experience

- Users can create and switch git workspaces, restore tabs and splits, and reattach to live PTYs
  owned by `sorcar-ptyd` after restarting the app.
- Users can edit files, inspect diffs, resolve git conflicts, and reach commands and settings via a
  keyboard-friendly command palette. The native GPUI desktop supports light, dark and system
  themes with Orca-grade workspace ergonomics.
- The JSON-RPC runtime powers the desktop and the `sorcar` CLI, and runs headless for CLI use.
  [UI](../features/ui.toml) · [Workspaces](../features/workspaces.toml) · [Terminals](../features/terminals.toml) ·
  [Git](../features/git.toml) · [Editor](../features/editor.toml) · [RPC](../features/rpc.toml) · [CLI](../features/cli.toml)

## 2. Adopted and extended SO engine

- The Rust workspace owns SO's accounts, usage, router, harness, supervisor with advisor and stall
  escalation, and mesh crates. The migration prunes `so-web`, the SO TUI and `so-workflow`.
- Chat and attached worker chats stream tokens and tool events during execution. Users can approve
  or deny harness-native tool requests independently of `ask_parent`, interrupt and resume without
  discarding run state, and rewind where the harness exposes that capability.
- Native GPUI Settings expose Accounts, Smart Router and Levels (including the system-1 provider),
  and Machines. The Board, Agent Tree, Timeline and interactive Task DAG let users follow runs,
  dependencies, live worker activity and review state. [Engine features](../features/engine.toml)

## 3. Cross-machine work and automatic project setup

- Dispatch to an already-joined mesh machine clones or fetches and caches the repository, resolves
  the requested base ref, syncs required local context, creates an isolated worktree, and runs
  approved project bootstrap before the agent starts. The desktop shows setup progress and
  actionable errors, and a failed setup blocks the start.
- Work can fail over to another eligible machine while exposing one authoritative result even if an
  earlier attempt reconnects. The user can inspect the diff, review and merge locally.
  [Distribution features](../features/distribution.toml)

## 4. Cross-machine account sync

- Add an account or enter an API key once. Account definitions, routing configuration and levels,
  and API keys sync end-to-end encrypted over the mesh, with optional Sorcar Cloud and zero
  plaintext secrets on the server.
- A valid Claude, Codex or agy OAuth sign-in follows the user via a single-holder lease. *Move here*
  and auto-transfer on dispatch move the login without another sign-in. Fencing prevents a former
  or stale holder from using the login concurrently. [Distribution features](../features/distribution.toml)

## 5. Remote-capable Artifacts and Design Canvas

- The local `wry` webview renders Artifacts and inline visuals from local and remote runs, fetched
  or streamed over mesh RPC for remote runs.
- Design Canvas displays local and remote live app previews using local loopback endpoints for
  mesh-forwarded remote dev-server ports. Sorcar RPC carries edits and annotations back to the
  workspace. Remote hosts can run without a GUI or GPU. [Canvas features](../features/canvas.toml)

## 6. Hybrid plugins

1. **Declarative** plugins load natively in Rust with zero plugin runtime. They provide themes,
   terminal palettes, icon themes, fonts, syntaxes, keymaps, commands, language packs and MCP server
   definitions.
2. **Out-of-process** plugins use JSON-RPC over stdio or a socket. The official TypeScript SDK runs
   on user-provided Bun, Node or Deno. Other languages can implement the protocol. Sorcar core
   ships without embedded Node or V8.
3. **Sandboxed UI** plugins render declarative component-tree JSON through `sorcar-ui-kit` or
   isolated HTML panels through `wry`. [Plugin features](../features/plugins.toml)

## Engineering, CI and release invariants

- Keep the pinned Rust toolchain and headless crates free of GPUI. Use feature IDs and acceptance
  tests, with rust-anything recordings for `parity = "oracle"` features, and enforce engineering
  rules with tests or gate checks. [Foundations](adr/0001-foundations.md) · [Rule registry](rules.toml) ·
  [Quality features](../features/quality.toml)
- Use the same `cargo xtask ci` gate locally and in CI. The full merge gate covers Linux, macOS and
  Windows and reports all failures. Keep build output on disk outside temp directories.
  [Roadmap quality milestone](adr/0004-roadmap.md#m0-codebase-quality-before-m1) ·
  [Build cache](adr/0003-build-cache-and-cleanup.md)
- Enforce Conventional Commits and one workspace version. Release-plz generates changelogs and tags
  releases. Cargo-dist builds checksummed CLI and PTY daemon distributions, and cargo-packager
  builds desktop bundles for Linux, macOS and Windows. [Release pipeline](adr/0005-release-pipeline.md)

## Out of scope until chartered

Computer use, device emulators, and ad-hoc Google, Slack, Linear and Jira IDE integrations.
WASM/WIT is an optional later plugin runtime.
