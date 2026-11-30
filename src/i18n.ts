import i18n, { type BackendModule } from "i18next";
import { initReactI18next } from "react-i18next";
import {
  loadLocaleResource,
  localeNamespaces,
  resolveLanguage,
  supportedLanguages,
} from "./i18n-resources";

const languageStorageKey = "oria-tunnel-language";
function storedLanguage() {
  try {
    return typeof window === "undefined"
      ? null
      : window.localStorage.getItem(languageStorageKey);
  } catch {
    return null;
  }
}
const initialLanguage = resolveLanguage(storedLanguage());

function applyLanguage(language: string) {
  const resolved = resolveLanguage(language);
  if (typeof document !== "undefined") document.documentElement.lang = resolved;
  try {
    if (typeof window !== "undefined")
      window.localStorage.setItem(languageStorageKey, resolved);
  } catch {
    // A blocked preferences store must not prevent a language change.
  }
}
i18n.on("languageChanged", applyLanguage);

const localBackend: BackendModule = {
  type: "backend",
  init() {},
  read(language, namespace, done) {
    void loadLocaleResource(language, namespace).then(
      (resource) => done(null, resource),
      (error: Error) => done(error, null),
    );
  },
};

export const i18nReady = i18n.use(localBackend).use(initReactI18next).init({
  lng: initialLanguage,
  fallbackLng: "en",
  supportedLngs: supportedLanguages,
  load: "currentOnly",
  ns: localeNamespaces,
  defaultNS: "common",
  initAsync: false,
  returnEmptyString: false,
  interpolation: { escapeValue: false },
});

export default i18n;
