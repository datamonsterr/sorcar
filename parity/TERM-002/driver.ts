import { resolveUnixPaneShellPath } from '../../src/main/daemon/shell-readiness/shell-ready'

export function recordShellPath(input: { env: Record<string, string>; shellOverride?: string; defaultShell?: string; processShell?: string | null }): string {
  const previous = process.env.SHELL
  if (input.processShell == null) delete process.env.SHELL
  else process.env.SHELL = input.processShell
  try { return resolveUnixPaneShellPath(input.env, input.shellOverride, input.defaultShell) }
  finally { if (previous === undefined) delete process.env.SHELL; else process.env.SHELL = previous }
}
