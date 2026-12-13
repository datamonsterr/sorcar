import { prepareQuickOpenFiles, rankQuickOpenFiles } from '../../src/shared/quick-open/quick-open-path-search'

export function rankPaths(query: string, paths: string[]): string[] {
  return rankQuickOpenFiles(query, prepareQuickOpenFiles(paths)).map((result) => result.path)
}
