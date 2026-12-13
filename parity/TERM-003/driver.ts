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
    const keys = new Set([
      ...Object.keys(input.env),
      'TERM',
      'COLORTERM',
      'TERM_PROGRAM',
      'NO_COLOR',
      'LANG'
    ])
    // SORCAR_TERMINAL_HANDLE is Sorcar's product-specific identity, added by its acceptance.
    keys.delete('SORCAR_TERMINAL_HANDLE')
    return Object.fromEntries([...keys].filter((key) => env[key] !== undefined).map((key) => [key, env[key]]))
  } finally {
    if (previous === undefined) delete process.env.LANG
    else process.env.LANG = previous
  }
}
