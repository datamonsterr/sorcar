# ADR-0001: Foundations

Status: accepted (2026-12-11)

The follow-up engine-adoption PR will move SO into the sorcar workspace. The SO integration
decision below governs the current checkout until that migration lands. [ADR-0006](0006-final-state-and-engine.md)

## Decisions

1. **Stack**: Rust (edition 2024, pinned toolchain), GPUI for the UI, tokio for async, SQLite (rusqlite, bundled) for persistence, JSON-RPC 2.0 for the runtime and CLI.
2. **SO integration**: client of the per-user `so daemon` via `so_supervisor::SupervisorClient` and `so_core::proto` (git dependency on datamonsterr/so, pinned rev). No in-process supervisor, no MCP-only path.
3. **Parity**: each feature gets Rust acceptance tests written from Orca behaviour (its tests and golden journeys). Headless pure-logic units ported from Orca (parsers, protocol codecs) also get rust-anything oracle recordings.
4. **Platforms**: CI runs the full gate on Linux, macOS and Windows from day one.
5. **Rules are checks**: every rule lives in `cargo xtask ci` (steps: `cargo xtask ci --list`), and `docs/rules.toml` names the check of each rule written in prose. No rule exists only in prose.
6. **Layering**: headless crates never depend on GPUI. Only `sorcar-ui` (and the app binary) depends on GPUI, so most behaviour is testable without a window.
