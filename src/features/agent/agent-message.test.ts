import { describe, expect, it } from "vitest";
import i18n from "@/i18n";
import {
  agentErrorMessage,
  agentServiceActionLabel,
  projectActionKey,
} from "./agent-message";

describe("Agent desktop copy", () => {
  it("translates the selected language’s known errors and built-in service actions", async () => {
    const previous = i18n.language;
    try {
      await i18n.changeLanguage("fr");
      expect(agentErrorMessage("task_closed")).toBe(
        "Cette session de projet est terminée.",
      );
      expect(agentServiceActionLabel("$health", "$health")).toBe(
        i18n.t("service.checkHealth", { ns: "commands" }),
      );
      expect(agentErrorMessage("External detail {{value}}")).toBe(
        "External detail {{value}}",
      );
      expect(agentServiceActionLabel("my-action", "Custom label")).toBe(
        "Custom label",
      );
    } finally {
      await i18n.changeLanguage(previous);
    }
  });

  it("identifies deletion from a project history as a file operation", () => {
    expect(projectActionKey("delete")).toBe("agentAccess.filedelete");
    expect(projectActionKey("write")).toBe("agentAccess.write");
  });
});
