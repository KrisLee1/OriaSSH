import { describe, expect, it } from "vitest";
import { displayCommand } from "./command-display";

describe("CLI command preview", () => {
  it("keeps GPU query flags readable", () => {
    expect(
      displayCommand(["nvidia-smi", "--query-gpu=index,name", "--format=csv"]),
    ).toBe("nvidia-smi --query-gpu=index,name --format=csv");
  });

  it("preserves argument boundaries and literal shell characters", () => {
    expect(displayCommand(["echo", "", "a b", "$HOME", "a'b", "&&"])).toBe(
      "echo '' 'a b' '$HOME' 'a'\\''b' '&&'",
    );
    expect(displayCommand(["A=B", "a=b"])).toBe("'A=B' a=b");
    expect(displayCommand(["if"])).toBe("'if'");
  });
});
