import { createAgentStatusOscProcessor } from '../../src/shared/agent-status/transport/agent-status-osc'
import { Utf8CarryDecoder } from '../../src/main/pty/rust-pty-host/utf8-carry-decoder'

export function recordUtf8OscChunks(input: { chunks: number[][] }): unknown {
  const decoder = new Utf8CarryDecoder()
  const process = createAgentStatusOscProcessor()
  let decoded = ''
  const payloads: unknown[] = []
  const accept = (bytes: number[]): void => {
    const text = decoder.write(Buffer.from(bytes))
    decoded += text
    payloads.push(...process(text).payloads.map(({ state, prompt }) => ({ state, prompt })))
  }
  for (const chunk of input.chunks) accept(chunk)
  const tail = decoder.end()
  if (tail.length > 0) {
    decoded += tail
    payloads.push(...process(tail).payloads.map(({ state, prompt }) => ({ state, prompt })))
  }
  return { decoded, payloads }
}
