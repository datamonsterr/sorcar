# ADR-0004: Milestones after v1

Status: accepted (2026-12-12), M1 inserted the same day. Order set by the user. Each milestone starts with a feature catalogue (`features/*.toml`, status planned) mined from Orca and SO, and an open-questions pass with the user, before implementation.

## M1: Chat and orchestration experience (Orca + SO merged)
Goal: chat feels as good as Orca's native chat, and orchestrating through SO creates a new workspace and chat per worker that the user can watch and talk to. SO's configuration surfaces become sorcar settings next to Orca's. None of this exists in v1 (checked 2026-12-12: only headless account and route-preview logic exists).
1. **Chat fidelity**: live token and tool streaming, live tool approvals, stop/resume, rewind where the harness allows it. Supersedes ADR-0002's "approvals only via ask_parent": SO's harness drivers are extended (PRs on datamonsterr/so) to pass streaming and approval events through runs.
2. **Accounts in settings**: account list, add, login, enable/disable, flag, remove, headroom, as Orca's settings UI does, backed by the v1 ACCT logic.
3. **Smart router settings**: a new settings section for SO routing with a fast "system 1" model that scores task complexity and picks level, harness, model and account; edit levels, preview routes. Replaces open question 32's "levels stay in SO's UI".
4. **Agent visualization**: parent/child tree of workspaces and agents (coordinator chat, worker workspaces, SO subagents), replacing WS-019's p2 lineage.
5. **Timeline tab**: a new tab type next to terminal in the new-tab menu, showing a live timeline of SO runs and subagents; a setting turns it on by default for sessions with multiple SO subagents. Replaces open question 33's link-out and ORCH-029.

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
