import type { TFunction } from "i18next";
import { formatNativeMessage } from "./native-message";

/** Keep error identifiers in state and translate them with the current render. */
export function formatUiError(
  value: string,
  translate: TFunction,
  errorNamespace?: string,
) {
  if (value === "updateInstalling") {
    return translate("phase.installing", { ns: "updater" });
  }
  return formatNativeMessage(
    translate(value, {
      nsSeparator: false,
      defaultValue: translate(`error.${value}`, {
        ns: errorNamespace,
        nsSeparator: false,
        defaultValue: value,
      }),
    }),
    translate,
  );
}
