RPC-003 is spec-parity because Sorcar intentionally speaks JSON-RPC 2.0 per ADR-0001:7,
while pinned Orca `c19ce4fcc3c412d771d19264180d0866e9598f4f` uses a different runtime envelope.
Orca's `src/cli/runtime/connection/transport-framing.test.ts` drives
`src/cli/runtime/connection/transport.ts::sendRequest`, which buffers newline-delimited socket
data and parses JSON. `src/shared/remote-runtime/rpc/runtime-rpc-envelope.ts::RuntimeRpcEnvelopeSchema`
validates `{id, ok, result|error, _meta}` responses; that envelope has no JSON-RPC `jsonrpc` member
and cannot provide a useful semantic comparison for Sorcar's acceptance. The schema validates
already-parsed responses and does not cover malformed JSON, line limits, unknown-method replies, or
server-side framing.

The `rpc_003_framing_invalid_json_unknown_method_and_too_large` test in
`crates/sorcar-rpc/tests/it/rpc_protocol.rs` checks a JSON-RPC 2.0 success reply,
parse-error recovery, method-not-found response, the
1 MiB line limit, and continued connection usability. The acceptance in `features/rpc.toml` is
unchanged. No Orca oracle recording or allowlist exception is claimed.
