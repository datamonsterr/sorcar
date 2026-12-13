import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
require('tsx/cjs/api').register()
const { OrchestrationDb } = require('../../src/main/runtime/orchestration/db/orchestration-db.ts')

const runId = 'run_legacy_local'

export function promoteAfterDependencies(): unknown {
  const db = new OrchestrationDb(':memory:')
  try {
    const first = db.createTask({ id: 'task_first', runId, spec: 'first' })
    const second = db.createTask({ id: 'task_second', runId, spec: 'second' })
    const dependent = db.createTask({ id: 'task_dependent', runId, spec: 'dependent', deps: [first.id, second.id] })
    db.updateTaskStatus(first.id, 'completed')
    const afterFirst = db.getTask(dependent.id)?.status
    db.updateTaskStatus(second.id, 'completed')
    const afterSecond = db.getTask(dependent.id)?.status
    return { afterFirst, afterSecond }
  } finally {
    db.close()
  }
}
