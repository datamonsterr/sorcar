# ADR-0004: Milestones after v1

Status: accepted (2026-12-12), M1 inserted the same day. Order set by the user. Each milestone starts with a feature catalogue (`features/*.toml`, status planned) mined from Orca and SO, and an open-questions pass with the user, before implementation.

## M0: Codebase quality (before M1)
Goal: make the v1 codebase a clean base for many parallel agents. Done means each item is enforced by `cargo xtask ci` or a CI job, not by prose.
1. **Architecture and Rust practice**: review crate boundaries and public APIs (one owner per concept, no duplicated types across crates, thin RPC modules, error types per crate with thiserror, no stringly-typed IDs), apply the fixes, and encode the boundaries as checks (dependency direction, public-API surface, forbidden imports).
2. **UI/UX**: `sorcar-ui-model` owns headless view models, and `sorcar-ui-kit` owns GPUI primitives and theme tokens. Desktop views compose both in `sorcar-ui`. The component gallery previews live primitives in both themes with `cargo run -p sorcar-app --example component_gallery`. The editor keeps its document input handler. Compare the shell layout and user flows with Orca's renderer to identify gaps in the desktop experience.
3. **Rules as gates**: every rule that lives only in prose becomes a lint, test or xtask check; delete prose that restates what code or a check already says (README, ADRs keep decisions only).
4. **Test discipline**: spec-driven (features/*.toml first, then tests, then code) and test-driven; a test pyramid enforced by the gate (unit > integration > e2e counts per crate, fast unit tests); rust-anything set up and used for the `parity = "oracle"` features, with recordings committed.
5. **CI/CD on public GitHub**: fast and cheap, and **one run reports every failure** (user decision, 2026-12-12): no step or job stops the others. The OS matrix uses `fail-fast: false`; nextest runs with `--no-fail-fast`; `cargo xtask ci` runs every step and prints a summary of all failed steps at the end (exit non-zero if any failed). JUnit reports are uploaded, failing tests and measured test wall time go to the job summary, and `ci-ok` lists every job result and fails on any failure or cancellation. Tiers: a **draft gate** (Linux lint and tests), a **ready gate** (adds macOS and Windows when marked ready), and a **merge gate** (Linux, macOS and Windows on `merge_group`, plus full checks on pushes to main). Linux nextest wall time must stay under 120 seconds (QUAL-042); add archive/partition stages only if measurements show they improve cost. Pull request path classification skips builds for docs-only changes while preserving `ci-ok`; concurrency cancellation, shared caches and timeouts keep runs efficient. The repository is under a personal account; this decision leaves its branch protection/ruleset settings untouched.
6. **Release management** (user decisions): conventional commits enforced by a PR-title / commit-message check; **release-plz** opens a release PR with the version bump and CHANGELOG generated from commits; merging it tags `vX.Y.Z`; **cargo-dist** builds Linux, macOS and Windows artifacts and publishes the GitHub Release. Artifacts: the `sorcar` CLI and `sorcar-ptyd` binaries plus **unsigned** desktop bundles (AppImage/.deb, .dmg, .msi or zip). Code signing and notarization come later, when certificates exist.

## M1: Chat and orchestration experience (Orca + SO merged)
<!-- not a rule -->
Goal: chat feels as good as Orca's native chat, and orchestrating through SO creates a new workspace and chat per worker that the user can watch and talk to. SO's configuration surfaces become sorcar settings next to Orca's. None of this exists in v1 (checked 2026-12-12: only headless account and route-preview logic exists).
1. **Chat fidelity**: live token and tool streaming, live tool approvals, stop/resume, rewind where the harness allows it. Supersedes ADR-0002's "approvals only via ask_parent": SO's harness drivers are extended (PRs on datamonsterr/so) to pass streaming and approval events through runs.
2. **Accounts in settings**: account list, add, login, enable/disable, flag, remove, headroom, as Orca's settings UI does, backed by the v1 ACCT logic.
3. **Smart router settings**: a new settings section for SO routing with a fast "system 1" model that scores task complexity and picks level, harness, model and account; edit levels, preview routes. Replaces open question 32's "levels stay in SO's UI". System 1 provider options (user decision): **OpenRouter** (its system-1 models), **Cloudflare** (Clef / Clairic), or **Jev** (typesafe API). The user picks a provider, pastes an API key, and selects the model name. Keys are stored as secrets, never shown again in full.
4. **Agent visualization**: parent/child tree of workspaces and agents (coordinator chat, worker workspaces, SO subagents), replacing WS-019's p2 lineage.
5. **Timeline tab**: a new tab type next to terminal in the new-tab menu, showing a live timeline of SO runs and subagents; a setting turns it on by default for sessions with multiple SO subagents. Only runs started from sorcar are shown, not other SO clients (user decision). Replaces open question 33's link-out and ORCH-029.

<!-- not a rule -->
6. **Machines (SO mesh), user decision 2026-12-12**: where Orca manages each remote machine separately (one SSH host per connection), sorcar uses SO's **mesh of machines** so one engine spreads runs across many machines and scales horizontally. Spec: datamonsterr/so PR #152 (SPEC.md, SO ADRs 0022-0025); stories US-01..US-10 in stacked PRs #153-#162. Sorcar builds the UI and client side on top:
   - **Add machine**: a Machines settings page and an "Add machine" dialog that wraps `so invite` / `so join`. Sorcar words it as *add a machine / join this machine* and shows the short code (same network), the link (any network) and a QR code; joining one machine connects it to every member (US-01..03).
   - **Machine list**: every machine with status, caps, running runs and holder of each login; per-machine caps and the routing strategy (`fill_first`, `round_robin`, `agent`, `decider`) live next to the smart router settings (item 3, US-07).
   - **Accounts across machines**: account definitions sync through the mesh, each login has one holder and moves with `so account move` or automatically (US-04/05). This replaces any credential copying between machines; the accounts page (item 2) shows which machine holds each login and offers *Move here*. Takeover requires verified fencing as decided in [ADR-0006](0006-sorcar-cloud.md#fencing-offline-behavior-and-failure).
   - **Remote runs**: spawn a worker on a chosen machine or let routing choose (US-06/07); review and merge happen locally; the timeline (item 5) and agent tree (item 4) show the machine of each run; a run on a lost machine finishes elsewhere with one result (US-08).
   - **Sorcar cloud (optional)**: M1 records the design in [ADR-0006](0006-sorcar-cloud.md) only; no Cloud service code or deployment ships in M1. Future service work provides opt-in device enrollment, end-to-end encrypted account-definition backup (never live logins), and relay fallback. SO mesh remains independently usable without Cloud.
   - **Dependency**: SO PRs #152-#162 merged, then sorcar's pinned SO rev bumped. The SO mesh targets Linux first; on Windows sorcar runs it inside WSL.

## M2: Remote workspaces over the mesh
Open a workspace on another mesh machine: terminals (its `sorcar-ptyd`), files, git and chats run there and render locally, over the mesh transport from M1 instead of an SSH-tunnelled socket. Plain SSH hosts without SO remain a fallback (Orca's model). Reference: Orca `src/main/{ssh,orcad,managed-server}`.

## M3: Mobile, Android first, then iOS
<!-- not a rule -->
Rust core shared through UniFFI (sorcar-rpc client, view-models); native UI in Kotlin/Compose (Android) and SwiftUI (iOS). M1 delivers the Sorcar Cloud design in [ADR-0006](0006-sorcar-cloud.md) only; service implementation is deferred. In M3 the phone reaches a desktop or mesh machine through Sorcar Cloud, which provides pairing, splicing of phone and host connections, end-to-end encryption, and a push gateway. Reference: Orca `mobile/`, `cloud/`. M3 must validate relay guarantees and settle deployment choices before code.

## M4: Browser pane, artifacts, design canvas
Embedded native webview (wry: WebKitGTK, WebView2, WKWebView) hosted in a GPUI pane. Artifacts and the design canvas render as web pages inside it; automation via CDP where the platform webview allows it. Reference: Orca `src/main/browser`, `src/main/artifacts`.

## M5: Bots + automations
Triggered work (cron, PR watch, webhooks, Slack/Linear/GitHub) that runs through SO. Reference: Orca `src/main/{bots,automations,webhooks}`.

## Later
Everything else from Orca (plugins, computer use, emulators, Google/Slack/Linear/Jira integrations), each as its own milestone when chosen.
