# ADR-0004: Milestones after v1

Status: accepted (2026-12-12), M1 inserted the same day. The user set the milestone order. Before
implementation, each milestone starts with a planned feature catalogue (`features/*.toml`) based on
accepted Sorcar specs and relevant Orca and SO behaviour, and a review of open questions.

Sorcar is an Orca-inspired native Rust + GPUI multi-agent IDE that adopts and extends the SO
engine. This roadmap sequences the native desktop, engine, remote work, account sync, visual
surfaces and plugins. [Final State Acceptance Criteria](../AC.md) · [ADR-0006](0006-final-state-and-engine.md)

## M0: Codebase quality (before M1)
Goal: make the v1 codebase a clean base for many parallel agents. Done means each item is enforced by `cargo xtask ci` or a CI job, not by prose.
1. **Architecture and Rust practice**: review crate boundaries and public APIs (one owner per concept, no duplicated types across crates, thin RPC modules, error types per crate with thiserror, no stringly-typed IDs), apply the fixes, and encode the boundaries as checks (dependency direction, public-API surface, forbidden imports).
2. **UI/UX**: `sorcar-ui-model` owns headless view models, and `sorcar-ui-kit` owns GPUI primitives and theme tokens. Desktop views compose both in `sorcar-ui`. The component gallery previews live primitives in both themes with `cargo run -p sorcar-app --example component_gallery`. The editor keeps its document input handler. Compare the shell layout and user flows with Orca's renderer to identify gaps in the desktop experience.
3. **Rules as gates**: every rule that lives only in prose becomes a lint, test or xtask check; delete prose that restates what code or a check already says (README, ADRs keep decisions only).
4. **Test discipline**: spec-driven (features/*.toml first, then tests, then code) and test-driven; a test pyramid enforced by the gate (unit > integration > e2e counts per crate, fast unit tests); rust-anything set up and used for the `parity = "oracle"` features, with recordings committed.
5. **CI/CD on public GitHub**: fast and cheap, and **one run reports every failure** (user decision, 2026-12-12): no step or job stops the others. The OS matrix uses `fail-fast: false`; nextest runs with `--no-fail-fast`; `cargo xtask ci` runs every step and prints a summary of all failed steps at the end (exit non-zero if any failed). JUnit reports are uploaded, failing tests and measured test wall time go to the job summary, and `ci-ok` lists every job result and fails on any failure or cancellation. Tiers: a **draft gate** (Linux lint and tests), a **ready gate** (adds macOS and Windows when marked ready), and a **merge gate** (Linux, macOS and Windows on `merge_group`, plus full checks on pushes to main). Linux nextest wall time must stay under 120 seconds (QUAL-042); add archive/partition stages only if measurements show they improve cost. Pull request path classification skips builds for docs-only changes while preserving `ci-ok`; concurrency cancellation, shared caches and timeouts keep runs efficient. The repository is under a personal account; this decision leaves its branch protection/ruleset settings untouched.
6. **Release management** (user decisions): conventional commits enforced by a PR-title / commit-message check; **release-plz** opens a release PR with the version bump and CHANGELOG generated from commits; merging it tags `vX.Y.Z`; **cargo-dist** builds Linux, macOS and Windows artifacts and publishes the GitHub Release. Artifacts: the `sorcar` CLI and `sorcar-ptyd` binaries plus **unsigned** desktop bundles (AppImage/.deb, .dmg, .msi or zip). Code signing and notarization come later, when certificates exist.

## M1: Adopted engine, native chat and orchestration

1. **Engine adoption** brings the needed SO crates into the workspace and prunes `so-web`, the SO
   TUI and `so-workflow`. The migration changes the dependency and its CI rules together as defined
   in [ADR-0006](0006-final-state-and-engine.md).
2. **Chat fidelity** includes live token and tool streaming, harness-native approvals independent of
   `ask_parent`, non-destructive interrupt and resume, and capability-gated rewind. Orchestration
   opens a workspace and an attachable chat per worker so users can watch and talk to it.
3. **Native Accounts and Smart Router settings** cover account import, add, sign-in, enable, disable,
   cooldowns, removal and usage headroom. Users edit levels and preview the level, harness, model
   and account chosen for a task. The fast system-1 model scores complexity. Providers are OpenRouter,
   Cloudflare (Clef or Clairic), and Jev. Users choose the provider and model and supply a masked API
   key that is stored as a secret.
4. **Native orchestration views** include the Board and interactive Task DAG, the Agent Tree for
   coordinator and worker lineage, and a live Timeline tab for runs and subagents started in Sorcar.
   A setting opens the Timeline by default for sessions with multiple SO subagents.
5. **Machines** exposes mesh invitations and joining by code, link and QR, and shows member status,
   caps, active runs and login holders. Users can set machine caps and routing strategy (`fill_first`,
   `round_robin`, `agent`, `decider`). The mesh targets Linux first, with WSL on Windows.
   The upstream mesh design and its implementation stories are in datamonsterr/so PRs #152–#162.
   [Engine features](../../features/engine.toml)
6. **Sorcar Cloud** is design-only for M1. [ADR-0007](0007-sorcar-cloud.md) describes pairing,
   encrypted backup and relay. Mesh joins, worker dispatch and review work without a cloud deployment.
   [M1 acceptance criteria](../../features/m1.toml)

## M2: Remote workspaces, project setup and account sync

1. **Remote workspaces** run terminals (using the host's `sorcar-ptyd`), files, git and chats on a
   joined mesh machine and render them locally. Plain SSH hosts remain a workspace fallback.
2. **Automatic remote project setup** runs before the agent on a chosen or routed mesh machine.
   Clone or fetch, resolve the base ref, sync needed local context, isolate a worktree, and run
   approved bootstrap. Reuse the repository cache and show progress and actionable failures in the
   desktop. The Agent Tree and Timeline identify the execution machine. Failover leaves one
   authoritative result for local diff, review and merge.
3. **End-to-end encrypted account sync** shares account definitions, routing configuration and
   levels, and API keys over the direct mesh and optional Sorcar Cloud. The service can remember
   enrolled devices and relay connections, and receives zero plaintext secrets. Its design gets an
   ADR before implementation.
4. **Fenced OAuth transfer** keeps a single holder per valid Claude, Codex or agy subscription login.
   Accounts shows the holder and offers *Move here*. Dispatch can transfer the lease automatically
   so the user can keep working without another sign-in. [Distribution features](../../features/distribution.toml)

## M3: Mobile, Android first, then iOS

Share the Rust RPC client and view models through UniFFI, with native UI in Kotlin/Compose (Android)
and SwiftUI (iOS). The phone reaches the desktop or a mesh machine through **Sorcar Cloud** from M2,
extended for pairing, splicing phone and host connections, end-to-end encryption and push. The
relay design gets its own ADR before implementation. Reference: Orca `mobile/` and `cloud/`.

## M4: Browser pane, Artifacts and Design Canvas

A local `wry` webview (WebKitGTK, WebView2, WKWebView) in a GPUI pane renders local Artifacts and
inline visuals, and fetches or streams remote ones via mesh RPC. Design Canvas uses the same local
view for live previews. A remote dev-server port is forwarded over the mesh to local
`127.0.0.1:<port>`, and Sorcar RPC carries edits and annotations back to the remote workspace.
Remote hosts run without GUI or GPU. Browser pane automation can use CDP where supported.
[Canvas features](../../features/canvas.toml)

## M5: Bots + automations
Triggered work (cron, PR watch, webhooks, Slack/Linear/GitHub) that runs through SO. Reference: Orca `src/main/{bots,automations,webhooks}`.

## M6: Hybrid plugins

Deliver native declarative and data plugins with zero plugin runtime, then an out-of-process
JSON-RPC host over stdio or sockets and an official TypeScript SDK for the user's Bun, Node or Deno.
Finish with sandboxed UI panels using component-tree JSON through `sorcar-ui-kit` and isolated `wry`
HTML panels. [Plugin features](../../features/plugins.toml)

## Later

Computer use, device emulators and ad-hoc Google, Slack, Linear and Jira IDE integrations remain
outside scope until chartered. WASM/WIT is an optional later plugin runtime.
