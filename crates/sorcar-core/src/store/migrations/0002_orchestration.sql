-- Orchestration (sorcar-orchestration): runs, task DAG, dispatches, inbox, gates, idempotency.

CREATE TABLE orch_runs (
    id TEXT PRIMARY KEY,
    objective TEXT NOT NULL,
    coordinator TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'closed')),
    so_session_id TEXT,
    cwd TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_orch_runs_created ON orch_runs(created_at DESC);

CREATE TABLE orch_tasks (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES orch_runs(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    spec TEXT NOT NULL,
    display_name TEXT,
    status TEXT NOT NULL CHECK (status IN ('pending', 'ready', 'dispatched', 'completed', 'failed', 'blocked')),
    deps TEXT NOT NULL DEFAULT '[]',
    parent TEXT,
    result TEXT,
    note TEXT,
    attempt_series INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX idx_orch_tasks_run_status ON orch_tasks(run_id, status);

CREATE TABLE orch_task_deps (
    task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
    dep_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, dep_id)
);
CREATE INDEX idx_orch_task_deps_dep ON orch_task_deps(dep_id);

CREATE TABLE orch_dispatches (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
    run_id TEXT NOT NULL REFERENCES orch_runs(id) ON DELETE CASCADE,
    so_run_id TEXT NOT NULL,
    so_session_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('dispatched', 'completed', 'failed', 'circuit_broken', 'lost')),
    so_state TEXT NOT NULL,
    attempt INTEGER NOT NULL,
    harness TEXT,
    account TEXT,
    model TEXT,
    worktree_mode TEXT NOT NULL CHECK (worktree_mode IN ('new', 'current')),
    cwd TEXT,
    worktree TEXT,
    branch TEXT,
    warnings TEXT NOT NULL DEFAULT '[]',
    review INTEGER NOT NULL DEFAULT 0 CHECK (review IN (0, 1)),
    checks TEXT NOT NULL DEFAULT '[]',
    review_blocked INTEGER NOT NULL DEFAULT 0 CHECK (review_blocked IN (0, 1)),
    failed_checks TEXT NOT NULL DEFAULT '[]',
    check_results TEXT NOT NULL DEFAULT '[]',
    result TEXT,
    created_at INTEGER NOT NULL,
    finished_at INTEGER
);
CREATE INDEX idx_orch_dispatches_task ON orch_dispatches(task_id, attempt);
CREATE INDEX idx_orch_dispatches_run ON orch_dispatches(run_id);
CREATE INDEX idx_orch_dispatches_so_run ON orch_dispatches(so_run_id);
CREATE INDEX idx_orch_dispatches_status ON orch_dispatches(status);

CREATE TABLE orch_messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    run_id TEXT NOT NULL REFERENCES orch_runs(id) ON DELETE CASCADE,
    from_handle TEXT NOT NULL,
    to_handle TEXT NOT NULL,
    msg_type TEXT NOT NULL CHECK (msg_type IN ('status', 'worker_done', 'escalation', 'question', 'answer', 'message', 'review', 'decision_gate')),
    subject TEXT NOT NULL,
    body TEXT NOT NULL,
    priority TEXT NOT NULL CHECK (priority IN ('normal', 'high', 'urgent')),
    task_id TEXT,
    dispatch_id TEXT,
    so_run_id TEXT,
    options TEXT NOT NULL DEFAULT '[]',
    thread_id TEXT,
    payload TEXT NOT NULL DEFAULT '{}',
    read INTEGER NOT NULL DEFAULT 0 CHECK (read IN (0, 1)),
    answered INTEGER NOT NULL DEFAULT 0 CHECK (answered IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_orch_messages_inbox ON orch_messages(to_handle, read, seq);

CREATE TABLE orch_gates (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES orch_runs(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES orch_tasks(id) ON DELETE CASCADE,
    question TEXT NOT NULL,
    options TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL CHECK (status IN ('pending', 'resolved')),
    resolution TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_orch_gates_task ON orch_gates(task_id, status);

CREATE TABLE orch_requests (
    request_id TEXT PRIMARY KEY,
    method TEXT NOT NULL,
    params_hash TEXT NOT NULL,
    receipt_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE orch_seen_events (
    event_id TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL
);

CREATE TABLE orch_app (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
