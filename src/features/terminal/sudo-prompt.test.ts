import { describe, expect, it } from "vitest";
import { matchPasswordPrompt, sudoFeedbackCount } from "./sudo-prompt";

describe("sudo password feedback", () => {
  it("recognizes the bare local password prompt and preserves named sudo prompts", () => {
    expect(matchPasswordPrompt("Password: ", true)).toEqual({
      account: "",
      echoed: 0,
    });
    expect(matchPasswordPrompt("Password: **", true)).toEqual({
      account: "",
      echoed: 2,
    });
    expect(matchPasswordPrompt("[sudo] password for lcd: ", false)).toEqual({
      account: "lcd",
      echoed: 0,
    });
    expect(matchPasswordPrompt("Password: ", false)).toBeNull();
    expect(matchPasswordPrompt("Password: example", true)).toBeNull();
  });

  it("counts Unicode input and bracketed paste without counting the terminal delimiters", () => {
    expect(sudoFeedbackCount(0, "中😀")).toBe(2);
    expect(sudoFeedbackCount(2, "\x1b[200~a b\x1b[201~")).toBe(5);
    expect(sudoFeedbackCount(5, "\x1b[D")).toBe(5);
  });

  it("restores the placeholder after erase and clears feedback on submit or cancel", () => {
    expect(sudoFeedbackCount(2, "\x7f")).toBe(1);
    expect(sudoFeedbackCount(1, "\b")).toBe(0);
    expect(sudoFeedbackCount(0, "\b")).toBe(0);
    expect(sudoFeedbackCount(2, "\x15")).toBe(0);
    for (const end of ["\r", "\n", "\x03", "\x04", "\x1a"])
      expect(sudoFeedbackCount(2, end)).toBeNull();
  });
});
