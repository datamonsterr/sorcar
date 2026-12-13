import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
require('tsx/cjs/api').register()
const { OrchestrationDb } = require('../../src/main/runtime/orchestration/db/orchestration-db.ts')

export function resolveGateCase(): unknown {
  const db = new OrchestrationDb(':memory:')
  try {
    const run = db.createRun({ objective: 'oracle case', coordinatorHandle: 'coord', coordinatorPaneKey: null })
    const dependency = db.createTask({ id: 'task_dependency', runId: run.id, spec: 'dependency' })
    const task = db.createTask({ id: 'task_gated', runId: run.id, spec: 'gated', deps: [dependency.id] })
    const gate = db.createGate({ taskId: task.id, question: 'Proceed?' })
    const initial = db.getTask(task.id)?.status
    db.updateTaskStatus(dependency.id, 'completed')
    const afterDependency = db.getTask(task.id)?.status
    const first = db.resolveGate(gate.id, 'yes')
    const replay = db.resolveGate(gate.id, 'yes')
    let conflict: string | undefined
    try {
      db.resolveGate(gate.id, 'no')
    } catch (error) {
      conflict = typeof error === 'object' && error !== null && 'code' in error
        ? String(error.code)
        : error instanceof Error ? error.message : String(error)
    }
    return {
      initial,
      afterDependency,
      resolution: first.resolution,
      replayResolution: replay.resolution,
      finalTaskStatus: db.getTask(task.id)?.status,
      conflict
    }
  } finally {
    db.close()
  }
}
