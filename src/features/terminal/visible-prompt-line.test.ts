import { afterEach, describe, expect, it } from "vitest";
import { Terminal } from "@xterm/xterm";
import { submittedPromptLine } from "./observed-command";
import { visiblePromptLine } from "./visible-prompt-line";

describe("read-only smart terminal input", () => {
  const term = new Terminal({ cols: 32, rows: 5 });
  const write = (text: string) =>
    new Promise<void>((done) => term.write(text, done));
  afterEach(() => term.reset());

  it("shows the echoed line, including text after the cursor and trailing spaces", async () => {
    await write("$ echo 中文  ");
    expect(visiblePromptLine(term, "$")).toBe("echo 中文  ");
    await write("\x1b[5D");
    expect(visiblePromptLine(term, "$")).toBe("echo 中文  ");
  });

  it("reads the visible submitted command on line feed before any program output", async () => {
    const lines: (string | undefined)[] = [];
    const feed = term.onLineFeed(() =>
      lines.push(submittedPromptLine(term, "$")),
    );
    try {
      await write("$ echo 中文\r\nresult\r\n");
      expect(lines).toEqual(["echo 中文", undefined]);
      term.reset();
      await write("$ " + "x".repeat(38) + "\r\n");
      expect(lines.at(-1)).toBe("x".repeat(38));
      term.reset();
      await write("$ echo \x1b[8mprivate\x1b[0m\r\n");
      expect(lines.at(-1)).toBeUndefined();
    } finally {
      feed.dispose();
    }
  });

  it("keeps a PowerShell input line inline after ConPTY scrolls blank rows", async () => {
    await write(" \r\n> \r\n" + "\r\n".repeat(5) + "\x1b[H> ");
    expect(term.buffer.active.baseY).toBe(3);
    expect(visiblePromptLine(term, ">")).toBe("");

    const lines: (string | undefined)[] = [];
    const feed = term.onLineFeed(() => lines.push(submittedPromptLine(term, ">")));
    try {
      await write("Write-Output ready\r\n");
      expect(lines).toEqual(["Write-Output ready"]);
    } finally {
      feed.dispose();
    }
  });

  it("keeps the raw screen if the PowerShell buffer has real scrollback", async () => {
    await write("previous output" + "\r\n".repeat(7) + "\x1b[H> ");
    expect(visiblePromptLine(term, ">")).toBeNull();
  });

  it("leaves passwords, concealed cells, foreground output and alternate screens to xterm", async () => {
    for (const screen of [
      "[sudo] password for tester: ",
      "$ echo \x1b[8mconcealed\x1b[0m",
      "$ ls\r\noutput",
      "$ ls\x1b[2;1Houtput\x1b[1;3H",
      "\x1b[?1049h$ full screen",
    ]) {
      term.reset();
      await write(screen);
      expect(visiblePromptLine(term, "$")).toBeNull();
    }
  });
});
