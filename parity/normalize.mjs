// Rewrites a rust-anything recording so it is the same on every machine:
// the absolute `--inputs` path in each case's `from` becomes repo-relative.
// usage: node normalize.mjs <cases.jsonl in> <inputs path to record> <unit> >> out
import { readFileSync } from 'node:fs'

const [input, inputsPath, unit] = process.argv.slice(2)
const lines = readFileSync(input, 'utf8').split('\n').filter((l) => l.length > 0)
for (const line of lines) {
  const c = JSON.parse(line)
  if (c.from && typeof c.from === 'object' && 'file' in c.from) {
    c.from = { source: c.from.source, file: inputsPath }
  }
  c.unit = unit
  process.stdout.write(JSON.stringify(c) + '\n')
}
