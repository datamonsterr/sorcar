import xtermHeadless from '@xterm/headless'
import serializeAddon from '@xterm/addon-serialize'

const { Terminal } = xtermHeadless
const { SerializeAddon } = serializeAddon

export async function recordSnapshotRestore(input: { data: string; cols: number; rows: number }): Promise<unknown> {
  const source = new Terminal({ cols: input.cols, rows: input.rows, scrollback: 20, allowProposedApi: true })
  const addon = new SerializeAddon()
  source.loadAddon(addon)
  await new Promise<void>((resolve) => source.write(input.data, resolve))
  const ansi = addon.serialize()
  const restored = new Terminal({ cols: input.cols, rows: input.rows, scrollback: 20, allowProposedApi: true })
  await new Promise<void>((resolve) => restored.write(ansi, resolve))
  const buffer = restored.buffer.active
  const cells = Array.from({ length: restored.rows }, (_, row) =>
    Array.from({ length: restored.cols }, (_, col) => {
      const cell = buffer.getLine(buffer.baseY + row)?.getCell(col)
      if (!cell) return null
      const color = (foreground: boolean) => {
        const rgb = foreground ? cell.isFgRGB() : cell.isBgRGB()
        const isDefault = foreground ? cell.isFgDefault() : cell.isBgDefault()
        const value = foreground ? cell.getFgColor() : cell.getBgColor()
        return isDefault ? { default: true } : rgb ? { rgb: value } : { index: value }
      }
      return { chars: cell.getChars(), fg: color(true), bg: color(false), bold: !!cell.isBold(), italic: !!cell.isItalic(), underline: !!cell.isUnderline(), inverse: !!cell.isInverse() }
    })
  )
  const result = {
    rows: Array.from({ length: restored.rows }, (_, row) => buffer.getLine(buffer.baseY + row)?.translateToString(true) ?? ''),
    cursor: { col: buffer.cursorX, row: buffer.cursorY },
    altScreen: buffer.type === 'alternate',
    cells
  }
  source.dispose()
  restored.dispose()
  return result
}
