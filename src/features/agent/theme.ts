import { useEffect } from "react";
import type { OriaThemeRuntime } from "@oriatheme/runtime-dom";
import { useOriaTheme } from "@oriatheme/react";
import { invoke } from "@tauri-apps/api/core";
import {
  generateCustomThemeId,
  MAX_CUSTOM_THEME_COUNT,
  parseImportedTheme,
  renameImportedTheme,
} from "@/components/theme/theme-import";

type ThemeAction =
  | { action: "list" }
  | { action: "show" | "use"; id: string }
  | { action: "delete"; id: string }
  | { action: "edit"; id: string; name?: string; source: string }
  | { action: "create"; name: string; source: string };

export function applyThemeAction(
  runtime: OriaThemeRuntime,
  request: ThemeAction,
) {
  const snapshot = runtime.getSnapshot();
  const themes = [...snapshot.customThemes, ...snapshot.presets];
  if (request.action === "list") {
    return {
      active: snapshot.preference.activeThemeId,
      themes: themes.map(({ id, name, kind }) => ({ id, name, kind })),
    };
  }
  if (request.action === "create") {
    if (snapshot.customThemes.length >= MAX_CUSTOM_THEME_COUNT)
      throw Error("theme_limit");
    const parsed = parseImportedTheme(request.source);
    if (!parsed.ok) throw Error("invalid_theme");
    const id = generateCustomThemeId(
      request.name,
      themes.map((t) => t.id),
    );
    const theme = renameImportedTheme(parsed.theme, request.name, id);
    const added = runtime.importTheme(JSON.stringify(theme));
    return { id: added.id, name: added.name };
  }
  const current = themes.find(theme => theme.id === request.id);
  if (!current) throw Error("theme_not_found");
  if (request.action === "edit" || request.action === "delete") {
    if (current.kind !== "custom") throw Error("theme_immutable");
    if (request.action === "delete") {
      runtime.removeCustomTheme(request.id);
      return { id: request.id, active: runtime.getSnapshot().preference.activeThemeId };
    }
    const parsed = parseImportedTheme(request.source);
    if (!parsed.ok) throw Error("invalid_theme");
    const theme = runtime.updateCustomTheme(request.id, {
      name: request.name?.trim() ?? current.name,
      modes: parsed.theme.modes,
      metadata: parsed.theme.metadata ?? {},
    });
    return { id: theme.id, name: theme.name };
  }
  if (request.action === "show")
    return { theme: JSON.parse(runtime.exportTheme(request.id)) };
  runtime.setTheme(request.id);
  return { active: runtime.getSnapshot().preference.activeThemeId };
}

export function useAgentThemeQueue(queue?: string[]) {
  const { runtime } = useOriaTheme();
  useEffect(() => {
    async function process(id: string) {
      const action = await invoke<ThemeAction>("agent_theme_claim", { id });
      let result: unknown = null;
      let error: string | null = null;
      try {
        result = applyThemeAction(runtime, action);
      } catch (e) {
        error = e instanceof Error ? e.message : "theme_failed";
      }
      await invoke("agent_desktop_finish", { id, result, error });
    }
    // The main window claims each item once, including after a remount or overlapping snapshots.
    for (const id of queue ?? []) void process(id).catch(() => {});
  }, [queue, runtime]);
}
