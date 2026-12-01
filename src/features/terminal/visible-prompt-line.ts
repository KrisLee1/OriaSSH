import type { IBufferLine, Terminal } from "@xterm/xterm";

export function isPowerShellRepaintRow(row: IBufferLine | undefined): boolean {
  const text = row?.translateToString(true).trim();
  return !text || text === ">";
}

export function nativePromptOrigin(term: Terminal, symbol: string): number | null {
  const buffer = term.buffer.active;
  if (buffer.type !== "normal" || buffer.viewportY !== buffer.baseY) return null;
  if (buffer.baseY === 0) return 0;
  // Clearing or resizing ConPTY can scroll blank rows and old bare prompts
  // into the buffer while the current PowerShell prompt is being painted.
  if (symbol !== ">") return null;
  for (let y = 0; y < buffer.baseY; y++) {
    if (!isPowerShellRepaintRow(buffer.getLine(y))) return null;
  }
  return buffer.baseY;
}

// A native prompt hook clears the screen and prints its prompt on the first row.
// Keep xterm in charge whenever the screen is not a plain, single-line draft.
export function visiblePromptLine(
  term: Terminal,
  symbol: string,
): string | null {
  const buffer = term.buffer.active;
  const origin = nativePromptOrigin(term, symbol);
  if (origin === null || buffer.cursorY !== 0 || buffer.cursorX < 2) return null;
  const row = buffer.getLine(origin);
  if (!row || row.translateToString(false, 0, 2) !== symbol + " ") return null;
  for (let col = 0; col < row.length; col++) {
    if (row.getCell(col)?.isInvisible()) return null;
  }
  for (let y = 1; y < term.rows; y++) {
    if (buffer.getLine(origin + y)?.translateToString(true)) return null;
  }
  return row.translateToString(true, 2);
}
