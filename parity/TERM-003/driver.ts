import { createDaemonPtyEnvironment } from '../../src/main/daemon/pty-subprocess/spawn-environment'

export function recordTerminalEnvironment(input: {
  env: Record<string, string>
  sessionId: string
}): Record<string, string | null> {
  const previous = process.env.LANG
  if (input.env.LANG === undefined) delete process.env.LANG
  else process.env.LANG = input.env.LANG
  try {
    const env = createDaemonPtyEnvironment({ sessionId: input.sessionId, cols: 80, rows: 24, env: input.env })
    return Object.fromEntries(
      ['TERM', 'COLORTERM', 'TERM_PROGRAM', 'SORCAR_TERMINAL_HANDLE', 'NO_COLOR', 'LANG']
        .map((key) => [key, env[key] ?? null])
    )
  } finally {
    if (previous === undefined) delete process.env.LANG
    else process.env.LANG = previous
  }
}
