# ADR-0004: Milestones after v1

Status: accepted (2026-12-12), M1 inserted the same day. Order set by the user. Each milestone starts with a feature catalogue (`features/*.toml`, status planned) mined from Orca and SO, and an open-questions pass with the user, before implementation.

## M0: Codebase quality (before M1)
Goal: make the v1 codebase a clean base for many parallel agents. Done means each item is enforced by `cargo xtask ci` or a CI job, not by prose.
1. **Architecture and Rust practice**: review crate boundaries and public APIs (one owner per concept, no duplicated types across crates, thin RPC modules, error types per crate with thiserror, no stringly-typed IDs), apply the fixes, and encode the boundaries as checks (dependency direction, public-API surface, forbidden imports).
2. **UI/UX**: extract a reusable GPUI component library (buttons, lists, trees, tabs, dialogs, inputs, toasts, theme tokens) used by every view; document-free layout structure; compare components, layout and user flows with Orca's renderer (`src/renderer/components`) and close the gaps that matter. View tests use the component library.
3. **Rules as gates**: every rule that lives only in prose becomes a lint, test or xtask check; delete prose that restates what code or a check already says (README, ADRs keep decisions only).
4. **Test discipline**: spec-driven (features/*.toml first, then tests, then code) and test-driven; a test pyramid enforced by the gate (unit > integration > e2e counts per crate, fast unit tests); rust-anything set up and used for the `parity = "oracle"` features, with recordings committed.
5. **CI/CD on public GitHub**: fast and cheap, and **one run reports every failure** (user decision, 2026-12-12): no step or job stops the others. The OS matrix and test partitions run in parallel with `fail-fast: false`; nextest runs with `--no-fail-fast`; `cargo xtask ci` runs every step and prints a summary of all failed steps at the end (exit non-zero if any failed); failures are uploaded as JUnit and summarized in the job summary, so one CI round gives the full list to fix at once. Speed comes from parallelism (matrix x nextest partitions, shared caches), not from stopping early. Tiers: a **draft gate** (fmt, clippy and unit tests for changed crates, Linux only, minutes), a **ready gate** (full Linux gate when the PR is marked ready), a **merge gate** (Linux, macOS and Windows through a merge queue), plus caching (sccache, rust-cache), path filters, concurrency cancellation and job timeouts.
6. **Release management** (user decisions): conventional commits enforced by a PR-title / commit-message check; **release-plz** opens a release PR with the version bump and CHANGELOG generated from commits; merging it tags `vX.Y.Z`; **cargo-dist** builds Linux, macOS and Windows artifacts and publishes the GitHub Release. Artifacts: the `sorcar` CLI and `sorcar-ptyd` binaries plus **unsigned** desktop bundles (AppImage/.deb, .dmg, .msi or zip). Code signing and notarization come later, when certificates exist.

## M1: Chat and orchestration experience (Orca + SO merged)
Goal: chat feels as good as Orca's native chat, and orchestrating through SO creates a new workspace and chat per worker that the user can watch and talk to. SO's configuration surfaces become sorcar settings next to Orca's. None of this exists in v1 (checked 2026-12-12: only headless account and route-preview logic exists).
1. **Chat fidelity**: live token and tool streaming, live tool approvals, stop/resume, rewind where the harness allows it. Supersedes ADR-0002's "approvals only via ask_parent": SO's harness drivers are extended (PRs on datamonsterr/so) to pass streaming and approval events through runs.
2. **Accounts in settings**: account list, add, login, enable/disable, flag, remove, headroom, as Orca's settings UI does, backed by the v1 ACCT logic.
3. **Smart router settings**: a new settings section for SO routing with a fast "system 1" model that scores task complexity and picks level, harness, model and account; edit levels, preview routes. Replaces open question 32's "levels stay in SO's UI". System 1 provider options (user decision): **OpenRouter** (its system-1 models), **Cloudflare** (Clef / Clairic), or **Jev** (typesafe API). The user picks a provider, pastes an API key, and selects the model name. Keys are stored as secrets, never shown again in full.
4. **Agent visualization**: parent/child tree of workspaces and agents (coordinator chat, worker workspaces, SO subagents), replacing WS-019's p2 lineage.
5. **Timeline tab**: a new tab type next to terminal in the new-tab menu, showing a live timeline of SO runs and subagents; a setting turns it on by default for sessions with multiple SO subagents. Only runs started from sorcar are shown, not other SO clients (user decision). Replaces open question 33's link-out and ORCH-029.

## M2: SSH / remote hosts
Remote host runs the full sorcar runtime: `sorcar serve`, `sorcar-ptyd` and `so daemon` installed on the host. The desktop connects through an SSH-tunnelled JSON-RPC socket. Terminals, git, agent chats and SO runs execute on the remote host. Reference: Orca `src/main/{ssh,orcad,managed-server}`.

## M3: Mobile, Android first, then iOS
Rust core shared through UniFFI (sorcar-rpc client, view-models); native UI in Kotlin/Compose (Android) and SwiftUI (iOS). The phone reaches the desktop or remote host through **our own relay cloud**, redesigned for sorcar (pairing, splice of phone and host connections, end-to-end encryption, push gateway). Reference: Orca `mobile/`, `cloud/`. The relay design gets its own ADR before M3 code.

## M4: Browser pane, artifacts, design canvas
Embedded native webview (wry: WebKitGTK, WebView2, WKWebView) hosted in a GPUI pane. Artifacts and the design canvas render as web pages inside it; automation via CDP where the platform webview allows it. Reference: Orca `src/main/browser`, `src/main/artifacts`.

## M5: Bots + automations
Triggered work (cron, PR watch, webhooks, Slack/Linear/GitHub) that runs through SO. Reference: Orca `src/main/{bots,automations,webhooks}`.

## Later
Everything else from Orca (plugins, computer use, emulators, Google/Slack/Linear/Jira integrations), each as its own milestone when chosen.
