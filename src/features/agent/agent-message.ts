import i18n from "@/i18n";
import { formatNativeMessage } from "@/lib/native-message";

export function agentErrorMessage(error: unknown) {
  const code = String(error);
  if (code === "version_conflict")
    return i18n.t("agentAccess.versionConflict", { ns: "tunnel" });
  if (code === "denied") return i18n.t("agentAccess.denied", { ns: "tunnel" });
  if (code === "review_required")
    return i18n.t("agentAccess.policyReason.review_required", { ns: "tunnel" });
  const key = "agentAccess.errors." + code;
  return i18n.exists(key, { ns: "tunnel" })
    ? i18n.t(key, { ns: "tunnel" })
    : formatNativeMessage(code);
}

export const projectActionKey = (action: string) =>
  action === "delete" ? "agentAccess.filedelete" : "agentAccess." + action;

export function agentServiceActionLabel(action?: string, label?: string) {
  switch (action) {
    case "$connect":
      return i18n.t("service.connect", { ns: "commands" });
    case "$status":
      return i18n.t("service.checkStatus", { ns: "commands" });
    case "$health":
      return i18n.t("service.checkHealth", { ns: "commands" });
    default:
      return label;
  }
}
