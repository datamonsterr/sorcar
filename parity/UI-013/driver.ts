import { scoreSettingsSearch } from '../../src/renderer/src/components/settings/search/settings-search'

export function scoreEntry(query: string, title: string, keywords: string[] = []): number {
  return scoreSettingsSearch(query, { title, keywords }, { firstEntryIsPane: false })
}
