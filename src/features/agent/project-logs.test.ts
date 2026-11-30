import { describe, expect, it } from "vitest";
import { mergeProjectLog } from "./project-logs";

function update(data: number[], epoch: number, base: number, start: number) {
  return {
    taskId: "task",
    epoch,
    base,
    start,
    end: start + data.length,
    bytes: btoa(String.fromCharCode(...data)),
  };
}

describe("Agent project log delivery", () => {
  it("assembles overlapping bytes across a live event and a snapshot", () => {
    const [a, b, c] = new TextEncoder().encode("中");
    const first = mergeProjectLog(undefined, update([61, a, b], 1, 0, 0));
    const second = mergeProjectLog(first, update([b, c, 10], 1, 1, 2));
    expect(second?.base).toBe(1);
    expect(new TextDecoder().decode(second?.bytes)).toBe("中\n");
    expect(mergeProjectLog(second, update([61, a, b], 1, 0, 0))).toBe(second);
  });

  it("accepts a recovered tail after a gap and drops data from an earlier build", () => {
    const initial = mergeProjectLog(undefined, update([65], 1, 0, 0));
    expect(mergeProjectLog(initial, update([67], 1, 0, 2))).toBeUndefined();
    const recovered = mergeProjectLog(initial, update([66, 67], 1, 1, 1));
    expect(recovered?.bytes).toEqual(Uint8Array.of(66, 67));
    const nextBuild = mergeProjectLog(recovered, update([], 2, 0, 0));
    expect(nextBuild?.bytes).toHaveLength(0);
    expect(mergeProjectLog(nextBuild, update([68], 1, 1, 3))).toBe(nextBuild);
  });
});
