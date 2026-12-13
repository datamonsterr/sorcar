At Orca `c19ce4fcc3c412d771d19264180d0866e9598f4f`, `promoteReadyTasks` in
`src/main/runtime/orchestration/db/tasks/task-store.ts` is recorded through a fresh
`OrchestrationDb(':memory:')` and covers multi-dependency completion promotion. The pinned source
does not expose a task dependency-update method or a cycle-validation entry point; its cited
`decision-gate-resolution.test.ts` only covers gate resolution. The local cycle-refusal behavior
therefore remains without a matching Orca case.
