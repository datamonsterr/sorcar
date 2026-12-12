import { createAgentStatusOscProcessor } from '../../src/shared/agent-status/transport/agent-status-osc'

export function recordAgentStatusPayloads(chunks: string[]): unknown[][] {
  const process = createAgentStatusOscProcessor()
  return chunks.map((chunk) => process(chunk).payloads.map(({ state, prompt }) => ({ state, prompt })))
}
