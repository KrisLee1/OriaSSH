import type { ResourceKey } from "i18next";

export const supportedLanguages = [
  "zh-CN",
  "zh-TW",
  "en",
  "ja",
  "ko",
  "de",
  "fr",
  "ru",
] as const;
export type SupportedLanguage = (typeof supportedLanguages)[number];

export const localeNamespaces = [
  "common",
  "tunnel",
  "icons",
  "updater",
  "commands",
  "terminal",
  "native",
  "files",
  "vnc",
];

// Vite emits bundled language chunks served by the app's asset origin.
const bundles = import.meta.glob<ResourceKey>("./public/locales/*/*.json", {
  import: "default",
});

export async function loadLocaleResource(language: string, namespace: string) {
  const load = bundles[`./public/locales/${language}/${namespace}.json`];
  if (!load) throw new Error(`Missing language resource: ${language}/${namespace}`);
  return load();
}

export function resolveLanguage(
  value: string | null | undefined,
): SupportedLanguage {
  const normalized = value?.replaceAll("_", "-").toLowerCase();
  if (normalized?.startsWith("zh")) {
    return /(?:^|-)hant(?:-|$)|^zh-(?:tw|hk|mo)(?:-|$)/.test(normalized)
      ? "zh-TW"
      : "zh-CN";
  }
  return (
    supportedLanguages.find(
      (code) => normalized === code || normalized?.startsWith(`${code}-`),
    ) ?? "zh-CN"
  );
}
