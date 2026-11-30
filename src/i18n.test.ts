import { beforeAll, describe, expect, it } from "vitest";
import { createInstance, type Resource } from "i18next";
import { readFileSync, readdirSync } from "node:fs";
import ts from "typescript";
import i18n from "./i18n";
import {
  loadLocaleResource,
  resolveLanguage,
  supportedLanguages,
} from "./i18n-resources";
import catalog from "./features/tunnels/connection-icon-catalog.json";

const resources: Resource = {};
beforeAll(async () => {
  await Promise.all(
    supportedLanguages.map(async (language) => {
      const directory = new URL(
        `./public/locales/${language}/`,
        import.meta.url,
      );
      const namespaces = readdirSync(directory)
        .filter((file) => file.endsWith(".json"))
        .map((file) => file.slice(0, -5));
      resources[language] = Object.fromEntries(
        await Promise.all(
          namespaces.map(async (namespace) => [
            namespace,
            await loadLocaleResource(language, namespace),
          ]),
        ),
      );
    }),
  );
});

function flatten(value: unknown, prefix = ""): Record<string, string> {
  return Object.fromEntries(
    Object.entries(value as Record<string, unknown>).flatMap(([key, item]) =>
      typeof item === "string"
        ? [[prefix + key, item]]
        : Object.entries(flatten(item, prefix + key + ".")),
    ),
  );
}
const baseKey = (key: string) =>
  key.replace(/_(zero|one|two|few|many|other)$/, "");
const parameters = (value: string) =>
  [
    ...new Set(
      [...value.matchAll(/\{\{\s*([^},]+)(?:,[^}]+)?\s*\}\}/g)].map((match) =>
        match[1].trim(),
      ),
    ),
  ].sort();

function staticStrings(node?: ts.Expression): string[] {
  if (!node) return [];
  if (ts.isStringLiteralLike(node)) return [node.text];
  if (ts.isConditionalExpression(node))
    return [...staticStrings(node.whenTrue), ...staticStrings(node.whenFalse)];
  if (ts.isArrayLiteralExpression(node))
    return node.elements.flatMap(staticStrings);
  return [];
}

function literalTranslations(source: ts.SourceFile) {
  const translations: [namespace: string, key: string][] = [];
  const visit = (node: ts.Node, inherited: ReadonlyMap<string, string>) => {
    let bindings = inherited;
    if (ts.isBlock(node) || ts.isSourceFile(node)) {
      const local = new Map(inherited);
      for (const statement of node.statements) {
        if (!ts.isVariableStatement(statement)) continue;
        for (const { name, initializer } of statement.declarationList
          .declarations) {
          if (
            !ts.isObjectBindingPattern(name) ||
            !initializer ||
            !ts.isCallExpression(initializer) ||
            initializer.expression.getText(source) !== "useTranslation"
          )
            continue;
          const [namespace = "common"] = staticStrings(
            initializer.arguments[0],
          );
          for (const element of name.elements) {
            if (
              ts.isIdentifier(element.name) &&
              (element.propertyName ?? element.name).getText(source) === "t"
            )
              local.set(element.name.text, namespace);
          }
        }
      }
      bindings = local;
    }
    if (ts.isCallExpression(node)) {
      const expression = node.expression.getText(source);
      const namespace =
        bindings.get(expression) ??
        (expression === "i18n.t" ? "common" : undefined);
      if (namespace) {
        const options = node.arguments[1];
        const explicitNamespace =
          options && ts.isObjectLiteralExpression(options)
            ? options.properties.find(
                (property): property is ts.PropertyAssignment =>
                  ts.isPropertyAssignment(property) &&
                  property.name.getText(source) === "ns",
              )
            : undefined;
        const namespaces = explicitNamespace
          ? staticStrings(explicitNamespace.initializer)
          : [namespace];
        for (const key of staticStrings(node.arguments[0])) {
          if (key.includes(":")) {
            const [prefix, name] = key.split(":", 2);
            translations.push([prefix, name]);
          } else {
            for (const ns of namespaces) translations.push([ns, key]);
          }
        }
      }
    }
    ts.forEachChild(node, (child) => visit(child, bindings));
  };
  visit(source, new Map());
  return translations;
}

describe("eight-language resources", () => {
  it("loads the selected language before publishing a change and keeps the English fallback", async () => {
    const previous = i18n.language;
    const changes: string[] = [];
    const changed = (language: string) => {
      expect(i18n.hasResourceBundle(language, "vnc")).toBe(true);
      changes.push(language);
    };
    i18n.on("languageChanged", changed);
    try {
      await Promise.all([i18n.changeLanguage("fr"), i18n.changeLanguage("de")]);
      expect(changes).toEqual(["de"]);
      expect(i18n.languages).toEqual(["de", "en"]);
      expect(i18n.hasResourceBundle("en", "vnc")).toBe(true);
      expect(i18n.t("desktop", { ns: "vnc" })).toBe(
        flatten(resources.de.vnc).desktop,
      );
    } finally {
      i18n.off("languageChanged", changed);
      await i18n.changeLanguage(previous);
    }
  });

  it("normalizes saved language variants without losing traditional Chinese", () => {
    for (const value of ["zh-TW", "zh_HK", "zh-MO", "zh-Hant", "zh-Hant-HK"])
      expect(resolveLanguage(value)).toBe("zh-TW");
    for (const value of ["zh-CN", "zh-Hans", "zh-SG"])
      expect(resolveLanguage(value)).toBe("zh-CN");
    expect(resolveLanguage("en-US")).toBe("en");
    expect(resolveLanguage("fr-CA")).toBe("fr");
    expect(resolveLanguage("invalid")).toBe("zh-CN");
  });

  it("covers every namespace, base key, and interpolation parameter without fallback", async () => {
    const namespaces = [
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
    for (const language of supportedLanguages) {
      expect(Object.keys(resources[language]).sort(), language).toEqual(
        [...namespaces].sort(),
      );
      const instance = createInstance();
      await instance.init({
        resources,
        lng: language,
        fallbackLng: false,
        load: "currentOnly",
        interpolation: { escapeValue: false },
      });
      for (const namespace of namespaces) {
        const english = flatten(resources.en[namespace]);
        const messages = flatten(resources[language][namespace]);
        expect(
          [...new Set(Object.keys(messages).map(baseKey))].sort(),
          `${language}/${namespace}`,
        ).toEqual([...new Set(Object.keys(english).map(baseKey))].sort());
        for (const [key, value] of Object.entries(messages)) {
          expect(
            value.trim().length,
            `${language}/${namespace}/${key}`,
          ).toBeGreaterThan(0);
          const base = baseKey(key);
          const template =
            english[key] ?? english[base] ?? english[`${base}_other`];
          expect(template, `${language}/${namespace}/${key}`).toBeTypeOf(
            "string",
          );
          expect(parameters(value), `${language}/${namespace}/${key}`).toEqual(
            parameters(template),
          );
          const args = Object.fromEntries(
            parameters(value).map((parameter) => [
              parameter,
              parameter === "count" ? 2 : `test-${parameter}`,
            ]),
          );
          const rendered = instance.t(key, { ns: namespace, ...args });
          expect(
            instance.exists(key, { ns: namespace }),
            `${language}/${namespace}/${key}`,
          ).toBe(true);
          expect(rendered).not.toMatch(/\{\{/);
        }
      }
    }
  });

  it("translates every catalog icon and emoji in all eight languages", () => {
    const keys = [
      ...catalog.icons.map((icon) => icon.id),
      ...catalog.emojis.map(
        (emoji) =>
          `emoji-${[...emoji.value].map((c) => c.codePointAt(0)!.toString(16)).join("-")}`,
      ),
    ];
    for (const language of supportedLanguages)
      expect(Object.keys(resources[language].icons).sort(), language).toEqual(
        [...keys].sort(),
      );
  });

  it("uses complete plural forms for localized counts", async () => {
    const counts = [0, 1, 2, 5, 21, 22, 100, 1_000_000, 1.5];
    const pluralFamilies = Object.keys(resources.en).flatMap((namespace) =>
      Object.keys(flatten(resources.en[namespace]))
        .filter((key) => key.endsWith("_one"))
        .map((key) => [namespace, baseKey(key)] as const),
    );
    for (const language of ["en", "de", "fr", "ru"]) {
      const instance = createInstance();
      await instance.init({
        resources,
        lng: language,
        fallbackLng: false,
        load: "currentOnly",
      });
      for (const [namespace, key] of pluralFamilies) {
        for (const count of counts) {
          const form = new Intl.PluralRules(language).select(count);
          expect(
            instance.exists(`${key}_${form}`, { ns: namespace }),
            `${language}/${namespace}/${key}/${form}`,
          ).toBe(true);
          expect(instance.t(key, { ns: namespace, count })).not.toContain("{{");
        }
      }
    }
  });

  it("covers Rust lifecycle, failure, and explicitly encoded native message identifiers", () => {
    const events = [
      "connecting",
      "authenticating",
      "binding",
      "listening",
      "verifying-host",
      "reconnecting",
      "stopped",
      "failed",
      "tested",
      "needs-attention",
      "target-reachable",
      "target-unreachable",
      "command-completed",
      "command-failed",
    ];
    const failures = [
      "network",
      "dns",
      "timeout",
      "authentication",
      "host-key",
      "bind",
      "forward-denied",
      "configuration",
      "remote-command",
    ];
    const nativeKeys = new Set<string>();
    for (const file of readdirSync(
      new URL("../src-tauri/src/", import.meta.url),
      { recursive: true },
    )
      .map(String)
      .filter((file) => file.endsWith(".rs"))) {
      const source = readFileSync(
        new URL(`../src-tauri/src/${file}`, import.meta.url),
        "utf8",
      );
      for (const match of source.matchAll(
        /native_message::(?:message|plain|text)\(\s*"([^"]+)"/g,
      ))
        nativeKeys.add(match[1]);
    }
    expect(nativeKeys.size).toBeGreaterThan(150);
    for (const language of supportedLanguages) {
      for (const key of [
        ...events,
        ...failures.map((failure) => `failure-${failure}`),
      ])
        expect(
          flatten(resources[language].tunnel)[key],
          `${language}/tunnel/${key}`,
        ).toBeTypeOf("string");
      for (const key of nativeKeys)
        expect(
          flatten(resources[language].native)[key],
          `${language}/native/${key}`,
        ).toBeTypeOf("string");
    }
  });

  it("resolves literal UI translation calls in each component's namespace", () => {
    const files = readdirSync(new URL("./", import.meta.url), {
      recursive: true,
    })
      .filter(
        (file) =>
          /\.(?:tsx|ts)$/.test(String(file)) &&
          !String(file).includes(".test.") &&
          !String(file).startsWith("public/"),
      )
      .map(String);
    const missing = new Set<string>();
    const english = new Map(
      Object.entries(resources.en).map(([namespace, bundle]) => {
        const keys = Object.keys(flatten(bundle));
        return [namespace, new Set([...keys, ...keys.map(baseKey)])] as const;
      }),
    );
    for (const file of files) {
      const text = readFileSync(
        new URL(file, new URL("./", import.meta.url)),
        "utf8",
      );
      const source = ts.createSourceFile(
        file,
        text,
        ts.ScriptTarget.Latest,
        true,
      );
      for (const [namespace, key] of literalTranslations(source)) {
        if (!english.get(namespace)?.has(key))
          missing.add(`${file}: ${namespace}/${key}`);
      }
    }
    expect([...missing].sort()).toEqual([]);
  });
});
