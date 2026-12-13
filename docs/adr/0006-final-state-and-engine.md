# ADR-0006: Final state and adopted SO engine

Status: accepted (2026-12-14)

## Context

Sorcar is an Orca-inspired native Rust + GPUI multi-agent IDE. Orca guides desktop ergonomics and
selected behaviour. Sorcar owns the agent experience and will adapt the SO engine as those needs
evolve. The desktop keeps native workspaces, persistent `sorcar-ptyd` terminals, git and editing,
settings, the command palette and themes. The desktop and `sorcar` CLI share the JSON-RPC runtime.
[Final State Acceptance Criteria](../AC.md) · [Roadmap](0004-roadmap.md)

## Decisions

1. **Adopt and extend SO (Option A).** A follow-up engine-adoption PR brings the needed SO crates
   into the sorcar workspace as editable source. This covers accounts, usage, router, harness,
   supervisor with advisor and stall escalation, and mesh. Prune `so-web`, the SO TUI, and
   `so-workflow` from the adopted engine. Native GPUI Settings (Accounts, Smart Router, Levels and
   Machines), Board, Agent Tree, Timeline and an interactive Task DAG provide their user-facing
   functions. Extend the harnesses to stream tokens and tool events, handle harness-native approval
   requests independently of orchestration's `ask_parent`, support non-destructive interrupt and
   resume, and gate rewind on harness capability. Attach to a worker chat to watch and talk to it
   in its workspace. [Engine features](../../features/engine.toml)
2. **Provision remote projects at dispatch.** The target is already joined to the user's mesh.
   Before starting the agent, clone or fetch the repository, resolve the requested base ref and
   sync necessary local context, create an isolated worktree, and run approved project setup and
   bootstrap. Cache the repository for reuse and surface progress and actionable errors in the
   originating IDE. On failover, another eligible machine prepares the workspace and one attempt
   supplies the authoritative result. A stale attempt cannot publish a competing result. The diff,
   review and merge are available locally. [Distribution features](../../features/distribution.toml)
3. **Sync account data and transfer OAuth leases.** Users add account definitions and API keys
   once. Account definitions, routing configuration and levels, and API keys sync end-to-end
   encrypted over the direct mesh or optional Sorcar Cloud, with zero plaintext secrets on the
   server. For valid OAuth subscription logins (Claude, Codex and agy), an encrypted handoff moves
   the login and its single-holder lease via *Move here* or automatically on dispatch. The next
   holder starts using the login after the prior holder has been fenced. A stale lease cannot
   launch or refresh the login. If a safe handoff cannot complete, surface the blocker without
   granting a second lease. A completed transfer requires no manual sign-in.
   [Distribution features](../../features/distribution.toml)
4. **Render Artifacts and Design Canvas locally for remote work.** A local `wry` webview renders
   Artifacts and inline visuals fetched or streamed over mesh RPC. Design Canvas and live app
   previews use a mesh-forwarded remote dev-server port exposed on local `127.0.0.1:<port>`.
   Sorcar RPC bridges edits and annotations back to the remote workspace. Remote machines require
   no GUI or GPU. [Canvas features](../../features/canvas.toml)
5. **Ship three plugin tiers.** Tier 1 loads declarative data natively in Rust with zero plugin
   runtime. It supports themes, terminal palettes, icon themes, fonts, syntaxes, keymaps, commands,
   language packs and MCP server definitions. Tier 2 hosts out-of-process JSON-RPC plugins over
   stdio or sockets. The official TypeScript SDK uses the user's Bun, Node or Deno, and the
   protocol accepts implementations in other languages. The core ships without embedded Node or V8.
   WASM/WIT can be evaluated later. Tier 3 sandboxes UI contributions as component-tree JSON rendered
   by `sorcar-ui-kit` or as isolated `wry` HTML panels. [Plugin features](../../features/plugins.toml)

## Migration boundary

The existing `layering` and `manifest` CI checks and the `docs/rules.toml` entries for the
`SupervisorClient` boundary and pinned `datamonsterr/so` dependency stay active until the
engine-adoption PR. That PR changes the integration, dependency source, rule entries and both
checks atomically. The historical foundations and Orca/SO split record the integration during this
transition. [ADR-0001](0001-foundations.md) · [ADR-0002](0002-orca-vs-so.md)
