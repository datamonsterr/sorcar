import xtermHeadless from '@xterm/headless'

const { Terminal } = xtermHeadless

export async function recordVtGrid(input: { data: string; cols: number; rows: number }): Promise<unknown> {
  const terminal = new Terminal({ cols: input.cols, rows: input.rows, scrollback: 20, allowProposedApi: true })
  await new Promise<void>((resolve) => terminal.write(input.data, resolve))
  const buffer = terminal.buffer.active
  const rows = Array.from({ length: terminal.rows }, (_, row) => buffer.getLine(buffer.baseY + row)?.translateToString(true) ?? '')
  const cells = Array.from({ length: terminal.rows }, (_, row) =>
    Array.from({ length: terminal.cols }, (_, col) => {
      const cell = buffer.getLine(buffer.baseY + row)?.getCell(col)
      if (!cell) return null
      const color = (foreground: boolean) => {
        const rgb = foreground ? cell.isFgRGB() : cell.isBgRGB()
        const isDefault = foreground ? cell.isFgDefault() : cell.isBgDefault()
        const value = foreground ? cell.getFgColor() : cell.getBgColor()
        return isDefault ? { default: true } : rgb ? { rgb: value } : { index: value }
      }
      return { chars: cell.getChars(), width: cell.getWidth(), fg: color(true), bg: color(false), bold: !!cell.isBold(), italic: !!cell.isItalic(), underline: !!cell.isUnderline(), inverse: !!cell.isInverse() }
    })
  )
  const result = { rows, cells, cursor: { col: buffer.cursorX, row: buffer.cursorY }, altScreen: buffer.type === 'alternate' }
  terminal.dispose()
  return result
}
