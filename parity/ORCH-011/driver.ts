import { createRequire } from 'node:module'

const require = createRequire(import.meta.url)
require('tsx/cjs/api').register()
const { OrchestrationDb } = require('../../src/main/runtime/orchestration/db/orchestration-db.ts')

const runId = 'run_legacy_local'

export function failAttempts(): unknown {
  const db = new OrchestrationDb(':memory:')
  try {
    const task = db.createTask({ id: 'task_breaker', runId, spec: 'breaker task' })
    const attempts = []
    for (let index = 0; index < 3; index += 1) {
      const dispatch = db.createDispatchContext({
        taskId: task.id,
        assigneeHandle: `term_worker_${index}`,
        creator: { kind: 'terminal', handle: 'term_coordinator' },
        maxDepth: 1
      })
      const failed = db.failDispatch(dispatch.id, `failure ${index + 1}`, { workerProcessExited: true })
      attempts.push({ dispatch: failed?.status, failureCount: failed?.failure_count, task: db.getTask(task.id)?.status })
    }
    db.updateTaskStatus(task.id, 'ready')
    const retry = db.createDispatchContext({
      taskId: task.id,
      assigneeHandle: 'term_retry',
      creator: { kind: 'terminal', handle: 'term_coordinator' },
      maxDepth: 1
    })
    const retryFailure = db.failDispatch(retry.id, 'fresh series?', { workerProcessExited: true })
    return { attempts, afterCoordinatorReset: { dispatch: retryFailure?.status, failureCount: retryFailure?.failure_count } }
  } finally {
    db.close()
  }
}
