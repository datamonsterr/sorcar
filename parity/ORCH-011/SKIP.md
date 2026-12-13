At Orca `c19ce4fcc3c412d771d19264180d0866e9598f4f`,
`src/main/runtime/orchestration/db/dispatch-context/dispatch-completion.ts::failDispatch` is
recorded against a fresh in-memory `OrchestrationDb`, including the third-failure transition. The
recorded coordinator reset case exposes a source difference: `createDispatchContext` carries the
prior `failure_count` forward, so the next failure is count 4 and circuit-broken. Sorcar starts a
new attempt series on coordinator reset. The worker-start refusal path is also not in this DB case.
