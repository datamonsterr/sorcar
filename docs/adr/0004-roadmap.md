# ADR-0004: Milestones after v1

Status: accepted (2026-12-12). Order set by the user. Each milestone starts with a feature catalogue (`features/*.toml`, status planned) mined from Orca, and an open-questions pass with the user, before implementation.

## M1: SSH / remote hosts
Remote host runs the full sorcar runtime: `sorcar serve`, `sorcar-ptyd` and `so daemon` installed on the host. The desktop connects through an SSH-tunnelled JSON-RPC socket. Terminals, git, agent chats and SO runs execute on the remote host. Reference: Orca `src/main/{ssh,orcad,managed-server}`.

## M2: Mobile, Android first, then iOS
Rust core shared through UniFFI (sorcar-rpc client, view-models); native UI in Kotlin/Compose (Android) and SwiftUI (iOS). The phone reaches the desktop or remote host through **our own relay cloud**, redesigned for sorcar (pairing, splice of phone and host connections, end-to-end encryption, push gateway). Reference: Orca `mobile/`, `cloud/`. The relay design gets its own ADR before M2 code.

## M3: Browser pane, artifacts, design canvas
Embedded native webview (wry: WebKitGTK, WebView2, WKWebView) hosted in a GPUI pane. Artifacts and the design canvas render as web pages inside it; automation via CDP where the platform webview allows it. Reference: Orca `src/main/browser`, `src/main/artifacts`.

## M4: Bots + automations
Triggered work (cron, PR watch, webhooks, Slack/Linear/GitHub) that runs through SO. Reference: Orca `src/main/{bots,automations,webhooks}`.

## Later
Everything else from Orca (plugins, computer use, emulators, Google/Slack/Linear/Jira integrations), each as its own milestone when chosen.
