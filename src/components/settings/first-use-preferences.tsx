import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AnimatePresence } from "motion/react";
import { useTranslation } from "react-i18next";
import { Modal, ModalActions } from "@/components/tunnel-form";
import { Button } from "@/components/ui/button";
import {
  Item,
  ItemActions,
  ItemContent,
  ItemGroup,
} from "@/components/ui/item";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { toast } from "@/components/ui/toast";
import { desktop } from "@/lib/bridge";
import { useAgentCliEnabled } from "@/features/agent/access";
import { agentErrorMessage } from "@/features/agent/agent-message";
import {
  ensureAgentSkill,
  pickAgentSkillDirectory,
  skillError,
  useSkillSnapshot,
} from "@/features/agent/onboarding";
import { InitialPreferenceSettings } from "./appearance-settings";

export const FIRST_USE_PREFERENCES_KEY = "oria-tunnel.initial-preferences.v1";

export function firstUsePreferencesCompleted(
  storage: Pick<Storage, "getItem"> | undefined,
): boolean {
  try {
    return storage?.getItem(FIRST_USE_PREFERENCES_KEY) === "completed";
  } catch {
    return false;
  }
}

function completed() {
  try {
    return firstUsePreferencesCompleted(window.localStorage);
  } catch {
    return false;
  }
}

export function FirstUsePreferences({ ready }: { ready: boolean }) {
  const { t } = useTranslation();
  const [pending, setPending] = useState(() => !completed());
  const existingCli = useAgentCliEnabled();
  const [cliChoice, setCliChoice] = useState<boolean>();
  const [addSkill, setAddSkill] = useState(true);
  const { snapshot: skill } = useSkillSnapshot(desktop && ready && pending);
  const [chosenRoot, setChosenRoot] = useState<string>();
  const destination = chosenRoot ?? skill?.installedRoot ?? skill?.defaultRoot;
  const [saving, setSaving] = useState(false);
  const submitting = useRef(false);
  const [error, setError] = useState("");
  const cli = cliChoice ?? existingCli ?? true;

  async function changeDirectory() {
    if (submitting.current) return;
    submitting.current = true;
    setSaving(true);
    setError("");
    try {
      const root = await pickAgentSkillDirectory(destination ?? null);
      if (root) setChosenRoot(root);
    } catch (failure) {
      setError(t("tunnel:agentAccess.onboarding." + skillError(failure)));
    } finally {
      submitting.current = false;
      setSaving(false);
    }
  }

  async function finish() {
    if (submitting.current) return;
    submitting.current = true;
    setSaving(true);
    setError("");
    try {
      const snapshot = await invoke<{ enabled: boolean; revision: number }>(
        "agent_snapshot",
      );
      const enabled = cliChoice ?? snapshot.enabled;
      if (enabled !== snapshot.enabled) {
        await invoke("agent_edit", {
          revision: snapshot.revision,
          edit: { op: "enable", enabled },
        });
      }
      if (enabled && addSkill) {
        try {
          const retained = await ensureAgentSkill(chosenRoot);
          if (retained)
            toast.add({
              title: t("tunnel:agentAccess.onboarding.skillPreviousKept", {
                path: retained,
              }),
              timeout: 0,
            });
        } catch (failure) {
          setError(t("tunnel:agentAccess.onboarding." + skillError(failure)));
          return;
        }
      }
    } catch (failure) {
      setError(agentErrorMessage(failure));
      return;
    } finally {
      submitting.current = false;
      setSaving(false);
    }
    completeWelcome();
  }

  function completeWelcome() {
    try {
      window.localStorage.setItem(FIRST_USE_PREFERENCES_KEY, "completed");
    } catch {
      toast.add({ type: "error", title: t("initialPreferences.saveFailed") });
    }
    setPending(false);
  }
  return (
    <AnimatePresence>
      {desktop && ready && pending && (
        <Modal
          title={t("initialPreferences.title")}
          description={t("initialPreferences.description")}
          close={error && !saving ? completeWelcome : finish}
          className="max-w-xl sm:max-w-xl"
        >
          <InitialPreferenceSettings />
          <ItemGroup className="settings-section-panel themed-surface gap-0 divide-y divide-border-strong/15 overflow-hidden rounded-xl">
            <Item role="listitem" className="rounded-none border-0">
              <ItemContent>
                <Label htmlFor="welcome-cli">
                  {t("tunnel:agentAccess.enable")}
                </Label>
              </ItemContent>
              <ItemActions>
                <Switch
                  id="welcome-cli"
                  checked={cli}
                  disabled={saving}
                  onCheckedChange={setCliChoice}
                />
              </ItemActions>
            </Item>
            <Item role="listitem" className="rounded-none border-0">
              <ItemContent>
                <Label
                  htmlFor="welcome-skill"
                  className={!cli ? "text-muted-foreground" : undefined}
                >
                  {t("tunnel:agentAccess.onboarding.addSkill")}
                </Label>
              </ItemContent>
              <ItemActions>
                <Switch
                  id="welcome-skill"
                  checked={cli && addSkill}
                  disabled={!cli || saving}
                  onCheckedChange={setAddSkill}
                />
              </ItemActions>
            </Item>
            <Item role="listitem" className="flex-nowrap rounded-none border-0">
              <ItemContent className="min-w-0">
                {destination && (
                  <code
                    dir="ltr"
                    title={destination}
                    className="min-w-0 truncate select-text text-sm"
                  >
                    {destination}
                  </code>
                )}
              </ItemContent>
              <ItemActions>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!cli || !addSkill || saving}
                  onClick={changeDirectory}
                >
                  {t("tunnel:agentAccess.onboarding.changeSkillDirectory")}
                </Button>
              </ItemActions>
            </Item>
          </ItemGroup>
          {error && (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          )}
          <ModalActions>
            <Button variant="primary-soft" disabled={saving} onClick={finish}>
              {t("initialPreferences.done")}
            </Button>
          </ModalActions>
        </Modal>
      )}
    </AnimatePresence>
  );
}
