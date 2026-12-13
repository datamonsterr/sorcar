import { evaluateDagConvergence } from '../../src/main/runtime/orchestration/coordinator/coordinator-dag-convergence'

export function evaluateCounts(counts: Record<string, number>): { state: string; logs: string[] } {
  const logs: string[] = []
  const db = { countTasksByStatus: () => counts }
  const state = evaluateDagConvergence(db as never, (message) => logs.push(message))
  return { state, logs }
}
