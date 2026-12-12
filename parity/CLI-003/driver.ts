import { COMMAND_SPECS } from '../../src/cli/specs'
import { parseArgs, validateCommandAndFlags } from '../../src/cli/arguments/args'

export function inspectArgs(argv: string[]): unknown {
  const paths = COMMAND_SPECS.map((spec) => spec.path)
  const parsed = parseArgs(argv, paths, COMMAND_SPECS)
  let error: string | null = null
  let errorData: unknown = null
  try { validateCommandAndFlags(COMMAND_SPECS, parsed) } catch (e) { error = e instanceof Error ? e.message : String(e); errorData = (e as { data?: unknown })?.data ?? null }
  return { commandPath: parsed.commandPath, flags: Object.fromEntries(parsed.flags), error, errorData }
}
