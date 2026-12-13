import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
require('tsx/cjs/api').register()
const { OrchestrationDb } = require('../../src/main/runtime/orchestration/db/orchestration-db.ts')

const runId = 'run_legacy_local'

export function createTaskCase(input: { kind: string }): unknown {
  const db = new OrchestrationDb(':memory:')
  try {
    const run = db.createRun({ objective: 'oracle case', coordinatorHandle: 'coord', coordinatorPaneKey: null })
    if (input.kind === 'missing_run') {
      try {
        db.createTask({ spec: 'orphan' })
        return { unexpected: 'created' }
      } catch (error) {
        return { error: error instanceof Error ? error.message : String(error) }
      }
    }
    if (input.kind === 'cross_run') {
      const foreignRun = db.createRun({ objective: 'foreign case', coordinatorHandle: 'coord', coordinatorPaneKey: null })
      const foreign = db.createTask({ id: 'task_foreign', runId: foreignRun.id, spec: 'foreign' })
      try {
        db.createTask({ id: 'task_local', runId: run.id, spec: 'local', deps: [foreign.id] })
        return { unexpected: 'created' }
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error)
        return { error: message.replace(run.id, runId) }
      }
    }
    if (input.kind === 'no_deps') {
      const task = db.createTask({ id: 'task_new', runId: run.id, spec: 'new task' })
      return { status: task.status, deps: JSON.parse(task.deps) }
    }
    const dependency = db.createTask({ id: 'task_dep', runId: run.id, spec: 'dependency' })
    if (input.kind === 'completed_dep') {
      db.updateTaskStatus(dependency.id, 'completed')
    }
    const task = db.createTask({ id: 'task_new', runId: run.id, spec: 'new task', deps: [dependency.id] })
    return { status: task.status, deps: JSON.parse(task.deps) }
  } finally {
    db.close()
  }
}
