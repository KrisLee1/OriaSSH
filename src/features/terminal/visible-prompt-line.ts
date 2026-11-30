import type { Terminal } from "@xterm/xterm";

// A native prompt hook clears the screen and prints its prompt at the origin.
// Keep xterm in charge whenever the screen is not a plain, single-line draft.
export function visiblePromptLine(
  term: Terminal,
  symbol: string,
): string | null {
  const buffer = term.buffer.active;
  if (
    buffer.type !== "normal" ||
    buffer.baseY !== 0 ||
    buffer.cursorY !== 0 ||
    buffer.cursorX < 2
  )
    return null;
  const row = buffer.getLine(0);
  if (!row || row.translateToString(false, 0, 2) !== symbol + " ") return null;
  for (let col = 0; col < row.length; col++) {
    if (row.getCell(col)?.isInvisible()) return null;
  }
  for (let y = 1; y < term.rows; y++) {
    if (buffer.getLine(y)?.translateToString(true)) return null;
  }
  return row.translateToString(true, 2);
}
