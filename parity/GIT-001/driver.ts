import { StatusPorcelainParser } from '../../src/shared/git/status/git-status-porcelain-parser'

/** Run the real incremental porcelain parser over the supplied transport chunks. */
export function parseChunks(chunks: string[], limit = 0): Record<string, unknown> {
  const parser = new StatusPorcelainParser()
  let exceeded = false
  for (const chunk of chunks) {
    exceeded = parser.update(chunk, limit) || exceeded
  }
  parser.finish()
  const branch: Record<string, unknown> = {}
  if (parser.branch.head !== undefined) branch.head = parser.branch.head
  if (parser.branch.branch !== undefined) branch.branch = parser.branch.branch
  if (parser.branch.upstreamName !== undefined) branch.upstreamName = parser.branch.upstreamName
  if (parser.branch.upstreamAheadBehind !== undefined) {
    branch.upstreamAheadBehind = parser.branch.upstreamAheadBehind
  }
  return {
    entries: parser.entries,
    statusRecords: parser.statusRecords,
    branch,
    statusLength: parser.statusLength,
    exceeded
  }
}
