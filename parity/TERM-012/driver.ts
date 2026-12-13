import {
  applyPlainShellDisambiguation,
  disambiguatePlainShellTabTitles
} from '../../src/shared/workspace-layout/tab-groups/tab-title-resolution'

export function recordTitleNumbering(input: {
  tabs: Array<Record<string, unknown> & { id: string; createdAt: number }>
  closeId: string
  generatedTitlesEnabled: boolean
}): unknown {
  const labels = disambiguatePlainShellTabTitles(input.tabs as never, input.generatedTitlesEnabled)
  return {
    initial: input.tabs.map(({ id }) => labels.get(id)?.label ?? null),
    afterClose: input.tabs.filter(({ id }) => id !== input.closeId).map((tab) =>
      applyPlainShellDisambiguation(tab as never, input.generatedTitlesEnabled, labels.get(tab.id))
    )
  }
}
