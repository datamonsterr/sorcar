At Orca `c19ce4fcc3c412d771d19264180d0866e9598f4f`, the task label's direct 60-code-unit seam is
`src/shared/text/surrogate-safe-text-slice.ts::sliceAtCodeUnitLimit`, and it is replayed here.
Task readiness filtering remains in SQLite `task-store.ts::listTasks`; `worker-list --limit` is
validated by the runtime request path. Neither behavior has a matching pure function in the pinned
Orca CLI source, so those parts are not inferred from the title-slicing recording.
