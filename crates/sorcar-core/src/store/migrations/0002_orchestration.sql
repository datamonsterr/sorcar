-- Orchestration (sorcar-orchestration): runs, task DAG, dispatches, inbox, gates, idempotency.
-- Owned by crates/sorcar-orchestration; filled in by that crate's store unit.
CREATE TABLE orch_placeholder (id INTEGER PRIMARY KEY);
DROP TABLE orch_placeholder;
