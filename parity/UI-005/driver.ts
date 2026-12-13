import { checkLayoutRoundTrip } from '../../src/shared/workspace-layout/persistence/workspace-layout-round-trip-check'
import {
  addWorkspace,
  emptySession,
  GIT_KEY,
  leaf
} from '../../src/shared/workspace-layout/persistence/workspace-layout-session.test-fixture'

export function profileRoundTrips(): unknown {
  const session = addWorkspace(emptySession(), GIT_KEY, [
    { id: 'group-a', tabs: [{ id: 'term-a', leaves: [[leaf(1), 'pty-a']] }] },
    { id: 'group-b', tabs: [{ id: 'term-b', leaves: [[leaf(2), 'pty-b']] }] },
    { id: 'group-c', tabs: [{ id: 'term-c', leaves: [[leaf(3), 'pty-c']] }] }
  ])
  session.tabGroupLayouts![GIT_KEY] = {
    type: 'split', direction: 'horizontal', ratio: 0.6,
    first: { type: 'leaf', groupId: 'group-a' },
    second: {
      type: 'split', direction: 'vertical', ratio: 0.5,
      first: { type: 'leaf', groupId: 'group-b' },
      second: { type: 'leaf', groupId: 'group-c' }
    }
  }
  return checkLayoutRoundTrip('local', session)
}
