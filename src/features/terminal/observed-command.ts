import { create } from "zustand";
import type { Terminal } from "@xterm/xterm";
import { nativePromptOrigin } from "./visible-prompt-line";

type ObservedCommand = {
  session: string;
  host: string;
  name: string;
  command: string;
};
export const useObservedCommands = create<{ items: ObservedCommand[] }>(() => ({
  items: [],
}));

export function clearObservedCommand(session: string) {
  const items = useObservedCommands.getState().items;
  if (items.some((item) => item.session === session))
    useObservedCommands.setState({
      items: items.filter((item) => item.session !== session),
    });
}
export function showObservedCommand(item: ObservedCommand) {
  useObservedCommands.setState(({ items }) => ({
    items: [...items.filter((old) => old.session !== item.session), item],
  }));
}

// Called on the first line feed following a session-scoped native shell prompt.
// Only read the echoed prompt line. Program output and subsequent input (e.g. sudo)
// must never be interpreted as commands.
export function submittedPromptLine(term: Terminal, symbol: string) {
  const buffer = term.buffer.active;
  const origin = nativePromptOrigin(term, symbol);
  if (origin === null || buffer.cursorY < 1) return;
  let command = "";
  for (let y = 0; y < buffer.cursorY; y++) {
    const row = buffer.getLine(origin + y);
    if (!row || (y > 0 && !row.isWrapped)) return;
    if (y === 0 && row.translateToString(false, 0, 2) !== symbol + " ") return;
    for (let x = 0; x < row.length; x++)
      if (row.getCell(x)?.isInvisible()) return;
    command += row.translateToString(y === buffer.cursorY - 1, y === 0 ? 2 : 0);
  }
  return command.trim() || undefined;
}
