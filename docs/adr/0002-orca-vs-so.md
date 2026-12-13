# ADR-0002: Orca vs SO responsibilities

Status: accepted (2026-12-11). Numbers refer to `features/OPEN_QUESTIONS.md`.

The follow-up engine-adoption PR will bring SO into the sorcar workspace. The decisions below
record the v1 integration and chat model. The planned engine and harness UX are defined in
[ADR-0006](0006-final-state-and-engine.md).

## Decided by the user

- **SO gaps are fixed in SO** (Q3, Q4, Q5): we add `list_runs`, `subscribe` (live events), account RPCs (add, login, enable, disable, flag, remove), an operator review capability (accept/reject runs from other sessions) and a Windows transport (named pipe) to datamonsterr/so through PRs. sorcar stays a `SupervisorClient`-only client.
- **Chat = SO runs** (Q14): every chat is an SO run (`isolation: none`, `prose_result: true`); follow-ups via `send_message`; approvals only via `ask_parent`; no rewind in v1.
- **Coordinator = human board + agent chat** (Q13): the runtime is the single writer of the sorcar-owned task DAG; a human drives it through the board UI, and an agent chat can drive it through `sorcar orchestration`.
- **PTYs live in `sorcar-ptyd`** (Q16): a detached child process owns PTYs; the app reattaches after restart; no live handover across versions.

## Defaults (the recommendations in `features/OPEN_QUESTIONS.md`, until the user overrides)

- sorcar owns the task DAG; each dispatch is one SO `spawn_agent` (Q1). One sorcar Run = one SO session connection (Q2).
- SO is the only account source of truth; no Orca keychain/auto-switch; SO failover replaces auto-continue (Q6, Q7).
- SO's `ask_parent`, stall handling, worktree isolation and depth limit win over Orca's equivalents (Q8-Q12).
- Runtime is a library embedded in the GUI and runnable headless as `sorcar serve` (Q17). Wire format JSON-RPC 2.0, `--json` CLI output keeps `{ok, result|error}` (Q18).
- Scope answers Q19-Q36 follow the recommendations.
