import { describe, expect, it } from "vitest";
import { createOriaThemeRuntime } from "@oriatheme/runtime-dom";
import { oriaDefaultTheme, oriaPresetThemes } from "@oriatheme/presets";
import { applyThemeAction } from "./theme";

describe("Agent theme actions", () => {
  it("edits the active custom theme in place and falls back after removal", () => {
    const runtime = createOriaThemeRuntime({
      presets: oriaPresetThemes,
      defaultThemeId: oriaDefaultTheme.id,
      storage: false,
    });
    const source = runtime.exportTheme(oriaDefaultTheme.id);
    const id = "agent-custom-theme";
    applyThemeAction(runtime, { action: "create", name: "Agent custom theme", source });
    applyThemeAction(runtime, { action: "use", id });
    expect(applyThemeAction(runtime, { action: "edit", id, name: "Updated", source })).toEqual({ id, name: "Updated" });
    expect(runtime.getSnapshot().preference.activeThemeId).toBe(id);
    expect(runtime.getSnapshot().customThemes).toHaveLength(1);
    expect(applyThemeAction(runtime, { action: "delete", id })).toEqual({
      id,
      active: oriaDefaultTheme.id,
    });
    expect(runtime.getSnapshot().customThemes).toHaveLength(0);
    expect(() => applyThemeAction(runtime, { action: "delete", id: oriaDefaultTheme.id })).toThrow("theme_immutable");
    expect(() => applyThemeAction(runtime, { action: "edit", id: oriaDefaultTheme.id, source })).toThrow("theme_immutable");
  });
});
