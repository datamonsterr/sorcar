# sorcar-orchestration design

Orca's coordinator/worker model (runs, task DAG, dispatch, inbox, ask/reply, review) executed on
SO runs. Decisions come from docs/adr/0002-orca-vs-so.md and features/OPEN_QUESTIONS.md (Q1-Q13).
Feature acceptance lines live in features/orchestration.toml (ORCH-xxx).

## Ownership

- sorcar owns Runs, Tasks, Dispatches, Messages (coordinator inbox), Gates and the idempotency
  ledger in its SQLite store (sorcar-core `Store`, migration file
  `crates/sorcar-core/src/store/migrations/0002_orchestration.sql`). Access the connection via
  `Store::conn()`.
- SO owns execution: each dispatch is exactly one SO `spawn_agent`. One sorcar Run = one SO
  session connection (`SoBackend::open_session`) held by the engine for the Run's lifetime.
  Runs spawned by an older session (e.g. before a sorcar restart) are reviewed/messaged/cancelled
  through the operator connection (`SoBackend::operator`).
- The runtime is the single writer: every mutation goes through `Orchestrator` (engine.rs),
  which serialises writes behind one async mutex. Never hold the store lock across an SO call
  unless the whole operation is one serialised mutation.

## Modules

| module | content |
|---|---|
| `error` | `OrchError {code, message, data}`; string codes mirror Orca (`invalid_argument`, `not_found`, `conflict`, `task_not_ready`, `circuit_broken`, `request_mismatch`, `answer_conflict`, `timeout`, `so_error`). |
| `model` | Records and enums (`Run`, `Task`, `TaskStatus`, `Dispatch`, `DispatchStatus`, `Message`, `MessageType`, `Gate`). Ids: `run_`, `task_`, `ctx_` (dispatch), `msg_`, `gate_`, `req_` + uuid simple. |
| `store` | `OrchStore<'a>` over `&rusqlite::Connection`: CRUD for every table, no policy. |
| `dag` | Pure DAG rules: dependency validation, initial status, promotion, cycle refusal, convergence (ORCH-002/003/022/023). |
| `deps_flag` | `--deps` parser (ORCH-004). |
| `preamble` | Worker prompt preamble (ORCH-006). |
| `backend` | `SoBackend` / `SoSession` traits + neutral SO types. The DAG and engine never import so-core. |
| `fake` | `FakeBackend` (cfg(test) or feature `test-fake`): records calls, scripted results. |
| `so_backend` | Real backend over `so_supervisor::SupervisorClient` (session connection per Run, operator connection, subscribe-based event pump). |
| `engine` | `Orchestrator<B: SoBackend>`: one method per command, `handle_event(SoEvent)`, `reconcile()`. |
| `board` | Board view-model for the future GPUI board (pure, built from a store snapshot). |

## Status model

Task: `pending` (unmet deps) -> `ready` -> `dispatched` -> `completed` | `failed`; `blocked` = deps met
but an unresolved decision gate (ORCH-022). The task view also carries `display` derived from its
live dispatch: `waiting` (open question), `pending_review`, `pending_review_blocked` (failed
checks), else equals status.

Dispatch: `dispatched` -> `completed` | `failed` | `circuit_broken` | `lost` | `cancelled`.
`so_state` mirrors the SO run state string. Circuit breaker: an attempt series counts dispatches
of a task that ended `failed` (SO run failed/cancelled after SO's own failover, or worker_done
failed); the 3rd failure marks the dispatch `circuit_broken` and the task `failed`. A coordinator
setting the task back to `ready` starts a new series (store `attempt_series` on the task).

## SO mapping

| sorcar | SO |
|---|---|
| worker-start | `spawn_agent{prompt: preamble+spec, harness|auto, account, model, effort, cwd, isolation: worktree (default, --worktree new) or none (--worktree current), review, checks, name}`; warnings attached to the receipt |
| worker asks | SO `ask_parent` -> `question_asked` event -> inbox `question` message (from `dispatch:<id>`, options) and task display `waiting`; `sorcar orchestration ask` is the CLI path for the same inbox (bounded 1..=1_800_000 ms) |
| reply | `send_message(run, body, kind: answer)` for an unanswered question; later replies go as `kind: message` |
| send --to dispatch:D / @all | `send_message(kind: message)`; receipt says `resumed` when SO resumed a finished run |
| SO `escalated` / stall | one inbox `escalation` (priority high) per dispatch+event |
| SO terminal state | succeeded without worker_done -> task completed with the run report/result; failed/cancelled -> dispatch failed, task back to ready (or failed by breaker), escalation names the state |
| review gate | `pending_review` state + `check_result` events -> task display pending_review(+blocked, failed check names); review = `get_run(diff:true)`; accept = `accept_run(merge?)`; reject = `reject_run(feedback)` (blank refused locally) |
| cancel | `cancel_agent` (SO cancels the subtree); dispatch failed, task failed with result `cancelled` |
| reconcile on start | for every live dispatch `get_run`: finished -> settle; unknown -> dispatch `lost` + escalation |
| depth | SO DEPTH_LIMIT (-32001) is surfaced unchanged as `so_error` with `data.soCode = -32001` |

## RPC

`sorcar-orchestration-rpc` registers `orchestration.<command>` methods. The CLI forwards flags
verbatim as params with kebab-case keys and string values (`{"task-title": "x", "deps": "[..]"}`),
switches as `true`. Results are camelCase JSON.
