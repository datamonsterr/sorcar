import { buildSplitNode, findClosedGroupSuccessorId } from '../../src/shared/workspace-layout/tab-groups/tab-group-layout-tree'

export function splitThenClose(): { tree: unknown; successor: string | null } {
  const left = buildSplitNode('A', 'N', 'horizontal', 'second')
  const tree = { ...left, first: { type: 'split', direction: 'vertical', first: { type: 'leaf', groupId: 'A' }, second: { type: 'leaf', groupId: 'C' }, ratio: 0.5 } }
  return { tree, successor: findClosedGroupSuccessorId(tree, 'A') }
}
