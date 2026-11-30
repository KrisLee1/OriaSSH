// The task activity panel and terminal workspace belong to the same desktop window.
let id: string | undefined;
export function terminalClientId() {
  return (id ??= crypto.randomUUID());
}
