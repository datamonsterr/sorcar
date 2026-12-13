# M1 implementation status and original catalogue audit

Scope is the accepted M1 section of [ADR-0004](../docs/adr/0004-roadmap.md). The new planned
acceptance catalogue is [m1.toml](m1.toml). Existing v1 IDs are left unchanged: CHAT-001..019,
ACCT-001..014 and ORCH-001..030 retain their existing contracts and test prefixes.

## Implementation status

The desktop now includes Codex streaming and controls, Board dispatch, Accounts and Routing,
worker views, Timeline and Machines. The SO dependency integrates the work tracked in
[SO #163](https://github.com/datamonsterr/so/pull/163). The accepted
[cloud design](../docs/adr/0007-sorcar-cloud.md) requires no deployed service for the mesh.

Linux verification covered the chat and orchestration golden journeys, account mutations,
routing persistence and masked provider settings. Two loopback machines joined by LAN code,
replicated cap and priority changes and retained an unreachable member. The SO integration
suite also exercised remote review and checkpoint recovery. The pinned Orca recording
comparison and Rust replay both passed for all 41 units. The M1 criteria use specification
tests and remain open independently of those recordings.

Remaining checks include live harness and provider interactions, mixed-client worker updates,
machine-decider selection, complete desktop recovery and review, native platform support and
physical devices. The worker views currently poll. Rewind depends on driver support.

## Original baseline before implementation

The sections below record the initial investigation and dependencies at the M0 checkpoint.
The implementation status above supersedes the original estimates and PR states.

The checked-out sorcar revision is `a537542` and pins SO revision `33fd2db` in Cargo.toml. That
pin predates mesh. Current code has headless chat persistence and SO run/event logic in
`crates/sorcar-agents`, plus a basic desktop chat tab in `crates/sorcar-ui/src/views/chat/` and
shell chat wiring. The existing chat UI lists/starts chats, displays transcript/tool rows and
streaming state, sends follow-ups and stops turns. It does not provide harness-native approval
requests, approval decisions, or rewind UI.

Headless account list/add/login/enable/disable/flag/remove and route preview exist in
`crates/sorcar-agents`; the desktop Accounts settings surface does not. Headless orchestration
engine, Board model, RPC and CLI exist in `crates/sorcar-orchestration*`, and a basic desktop Board
tab exists in `crates/sorcar-ui/src/views/board/` with review/reply/accept/reject flows. The Board
does not yet create orchestration runs/tasks or dispatch workers from the UI. Settings pages for
accounts/routing/machines, an Agents tree, and a Timeline tab are missing. Earlier M0 notes in
`features/M0_QUESTIONS.md` describe a stale baseline snapshot; this audit reflects the current
checked-out tree.

The pinned `sorcar-so` already uses SO's subscribe/list_runs RPC (SO PR #149 merged upstream), and
Sorcar's account service already calls account RPC methods. Existing Board and chat views provide
some UI coverage through current v1 IDs. Avoid changing their parity or claiming those views are
absent; new IDs describe the missing workflow completion and M1 surfaces.

## SO mesh dependency and upstream snapshot

Read-only `~/dev/sorcar/refs/so` was at main commit `194722b` (PR #145). GitHub state inspected
during this catalogue pass: SO #152–155 merged; #156 and #158–162 are draft, spec-only (one file
each); #157 is draft docs-only (12 files). #149 is merged and supplies list/subscribe. The M1 mesh
IDs map #156 US-04 account definitions, #157 US-05 account move, #158 US-06 remote run, #159 US-07
machine routing, #160 US-08 failover, #161 US-09 machine list, and #162 US-10 setup guide. M1 mesh UI
implementation depends on upstream US-04..US-10 implementation and merge, followed by updating
Sorcar's pinned SO revision; the roadmap states this dependency explicitly. SO mesh SPEC §22 is
the source contract for invite/join, machine status, holder/move, remote runs/routing/failover and
security. Join one machine to a mesh; do not assume two pre-existing meshes can be merged unless
SO later specifies and implements that behavior.

The accepted 2026-12-13 decisions supersede conflicting SO draft acceptance where stated:
M1 includes the mesh plus a cloud design ADR only; cloud service implementation is deferred to a
later milestone (pairing expansion M3), and M1 must not add a Sorcar deployment requirement.
Account takeover requires verified fencing evidence: an unreachable former holder and SO's draft
`--force` are not sufficient. Remote failover records each attempt separately; work may be repeated
while partitioned, and one authoritative attempt result is delivered.

The SO harness drivers currently launch with approvals disabled/unattended and expose interrupt
and resume operations; the local references do not show a delivered user approval request/decision
path. CHAT-021 therefore requires an SO driver/event dependency for actual harness-native approval
requests carrying a request ID. That contract is separate from SO `ask_parent`/`send_message(kind=
answer)`. Stop must use the driver's harness interrupt path where same-session resume is supported;
it must not be specified as destructive run cancellation. Rewind is gated on a future capability
reported by SO/the harness.

## Open questions and assumptions

1. **CLOUD-001 design detail:** user decided M1 ships only an accepted ADR for cloud; pairing
   expansion is deferred to M3, with backup and relay service timing to be decided there. The ADR
   must define opt-in new-device pairing, end-to-end encrypted account-definition backup/recovery
   (never live logins), relay threat model/metadata, deletion/recovery, and offline behavior. It
   must not add a deployment prerequisite to M1.
2. **Harness approval protocol:** SO must define which drivers can emit approval requests, the
   request ID lifetime, decision RPC/event shape, expiry/cancel behavior, and whether denial or
   timeout resumes the interrupted turn. CHAT-021 assumes request-scoped one-time decisions, but
   intentionally does not pick a transport or timeout.
3. **Stop and resume semantics:** verify each supported driver/harness's interrupt state and
   whether follow-up resumes the same native session. The acceptance says to preserve resume where
   SO reports it; the UI should present unsupported cases based on capabilities.
4. **Rewind:** “where the harness allows it” is intentionally capability-gated. No harness,
   checkpoint unit, or file-restore semantics are selected yet.
5. **Timeline source:** roadmap limits the timeline to runs started from Sorcar. Confirm that the
   SO session ownership/subscription data at the pinned revision is enough to enforce this for
   nested and remote runs; use upstream list/subscribe APIs after the pin is advanced.
6. **Board coordinator entry:** the existing engine supports a human-bound run, task creation,
   and dispatch. The exact desktop entry point and task form details are not fixed; ORCH-031 keeps
   acceptance at the observable create objective, add dependency-linked task, dispatch once and
   show the live run.
7. **Worker chat attachment:** the catalogue assumes attaching to an existing SO run is possible
   without a second spawn. Confirm whether chat transcripts can be restored from the SO run
   transcript and how a second local chat view is distinguished from the original coordinator.
8. **Routing provider capabilities:** roadmap permits OpenRouter, Cloudflare (Clef/Clairic), or Jev
   and asks the user to choose a provider/model. Confirm each provider's actual request schema,
   supported model naming and secret storage contract before implementation. Existing ACCT-011 is
   only headless preview and is not a system-1 complexity scorer.

## Independent implementation work map

These groups can start independently after catalogue/questions review; each should implement only
its listed IDs and coordinate the shared shell/tab infrastructure through the owner of ORCH-031.

| Work group | Feature IDs | Scope |
|---|---|---|
| Chat desktop | CHAT-020, CHAT-021 | Complete chat journey, native approval/interrupt/resume integration; blocked on SO approval event contract for native approvals |
| Accounts and router settings | ACCT-015, ACCT-016 | Account settings UI and SO-backed router settings/secret/provider UI |
| Board/orchestration | ORCH-031 | QUAL-024 end-to-end desktop orchestration journey: create run, add tasks/dependencies, dispatch and show existing worker |
| Agent tree and worker chat | ORCH-032 | Run hierarchy; worker chat observes events and sends follow-up on same SO run |
| Timeline | ORCH-033, ORCH-034 | Tab/lane details, owned-run filtering, multi-subagent default selection |
| Mesh invite/list/settings | MESH-001..002 | US-01..03 invite/join and US-07/09 status/settings; depends on merged SO #152..155, #159, #161 and updated pin |
| Mesh accounts/runs | MESH-003..004 | US-04..08 account definitions/move, remote dispatch/failover; depends on merged SO #156..160 and updated pin |
| Mesh setup | MESH-002 | US-10 guide; depends on merged SO #162 and updated pin |
| Cloud design only | CLOUD-001 | Accepted ADR for pairing, backup and relay; cloud service deferred, no new M1 deployment |
