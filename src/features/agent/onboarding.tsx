import { invoke } from "@tauri-apps/api/core";
import { sep } from "@tauri-apps/api/path";
import { FolderOpenIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { Modal, ModalActions } from "@/components/tunnel-form";
import { Button } from "@/components/ui/button";
import { CodeBlockCopyButton } from "@/components/ui/code-block";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";
import { cn } from "@/lib/utils";
import { toast } from "@/components/ui/toast";

interface SkillSnapshot {
  defaultRoot: string | null;
  installedRoot: string | null;
  updateAvailable: boolean;
  status: "missing" | "installed" | "modified";
}

interface SkillInstall {
  snapshot: SkillSnapshot;
  retainedPrevious: string | null;
}

const useSkill = create<{ snapshot?: SkillSnapshot; failed: boolean; changing: boolean }>(() => ({
  failed: false, changing: false,
}));
let skillRequest = 0;

function applySkillSnapshot(snapshot: SkillSnapshot) {
  skillRequest++;
  useSkill.setState({ snapshot, failed: false });
}

export async function refreshAgentSkill() {
  const request = ++skillRequest;
  try {
    const snapshot = await invoke<SkillSnapshot>("agent_skill_snapshot");
    if (request === skillRequest) useSkill.setState({ snapshot, failed: false });
  } catch {
    if (request === skillRequest) useSkill.setState({ failed: true });
  }
}

export function useSkillSnapshot(active: boolean) {
  const skill = useSkill();
  useEffect(() => {
    if (!active) return;
    const refresh = () => void refreshAgentSkill();
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [active]);
  return skill;
}

function skillFile(root: string) {
  const separator = sep();
  const prefix = root.endsWith(separator) ? root : root + separator;
  return prefix + "oriassh" + separator + "SKILL.md";
}

export function skillError(error: unknown) {
  const code = error instanceof Error ? error.message : String(error);
  switch (code) {
    case "skillConflict":
    case "skillUnavailable":
    case "skillWriteFailed":
    case "skillDirectoryRequired":
      return code;
    default:
      return "skillError";
  }
}

export function pickAgentSkillDirectory(initialDirectory: string | null) {
  return invoke<string | null>("agent_skill_pick_directory", { initialDirectory });
}

async function installAgentSkill(root: string | null) {
  const result = await invoke<SkillInstall>("agent_skill_install", { root });
  applySkillSnapshot(result.snapshot);
  return result;
}

export async function ensureAgentSkill(chosenRoot?: string) {
  const current = await invoke<SkillSnapshot>("agent_skill_snapshot");
  if (chosenRoot === undefined || chosenRoot === current.installedRoot) {
    if (current.status === "modified") throw new Error("skillConflict");
    if (current.status === "installed") {
      applySkillSnapshot(current);
      return null;
    }
  }
  const result = await installAgentSkill(chosenRoot ?? current.installedRoot);
  return result.retainedPrevious;
}

export function AgentPromptRow({ disabled }: { disabled: boolean }) {
  const { t } = useTranslation("tunnel");
  const { snapshot, failed } = useSkill();
  if (snapshot?.status === "installed" || (!snapshot && !failed)) return null;
  const prompt = t("agentAccess.onboarding.prompt");
  const copy = t("agentAccess.onboarding.copyPrompt");
  return (
    <Item role="listitem" className="rounded-none border-0" data-agent-onboarding-row="prompt">
      <ItemContent><ItemTitle>{t("agentAccess.onboarding.promptTitle")}</ItemTitle></ItemContent>
      <ItemActions className="max-w-full gap-1 rounded-md bg-muted/50 ps-2">
        <span className={cn("min-w-0 wrap-anywhere text-xs", disabled ? "select-none text-muted-foreground" : "select-text")}>
          {prompt}
        </span>
        <CodeBlockCopyButton disabled={disabled} value={prompt} size="icon-sm" aria-label={copy} title={copy} />
      </ItemActions>
    </Item>
  );
}

export function AgentSkillRow({ snapshot, failed, disabled, showPath = false, onOpen }: {
  disabled: boolean;
  snapshot?: SkillSnapshot;
  failed: boolean;
  showPath?: boolean;
  onOpen: () => void;
}) {
  const { t } = useTranslation("tunnel");
  const changing = useSkill(state => state.changing);
  const installedRoot = snapshot?.installedRoot;
  async function changeInstallation(action: "update" | "remove") {
    if (!installedRoot || disabled || failed || useSkill.getState().changing) return;
    useSkill.setState({ changing: true });
    try {
      const next = await invoke<SkillSnapshot>(action === "update" ? "agent_skill_update" : "agent_skill_remove", { expectedRoot: installedRoot });
      applySkillSnapshot(next);
      toast.add({ title: t(action === "update" ? "agentAccess.onboarding.skillUpdated" : "agentAccess.onboarding.skillRemoved") });
    } catch {
      toast.add({ type: "error", title: t(action === "update" ? "agentAccess.onboarding.skillUpdateFailed" : "agentAccess.onboarding.skillRemoveFailed", { path: skillFile(installedRoot) }) });
      await refreshAgentSkill();
    } finally {
      useSkill.setState({ changing: false });
    }
  }
  return (
    <Item role="listitem" className="rounded-none border-0" data-agent-onboarding-row="skill">
      <ItemContent className="min-w-24">
        <ItemTitle>{t("agentAccess.onboarding.skill")}</ItemTitle>
        {showPath && snapshot?.installedRoot && (
          <code dir="ltr" className="select-text wrap-anywhere text-xs text-muted-foreground">
            {skillFile(snapshot.installedRoot)}
          </code>
        )}
        {failed && <ItemDescription role="status">{t("agentAccess.onboarding.skillError")}</ItemDescription>}
        {!failed && snapshot?.installedRoot && snapshot.status !== "installed" && (
          <ItemDescription role="status">{t("agentAccess.onboarding.skillMissing")}</ItemDescription>
        )}
      </ItemContent>
      <ItemActions className="max-w-full flex-wrap gap-1.5">
        {snapshot?.updateAvailable && (
          <Button type="button" size="sm" variant="outline" disabled={disabled || failed || changing}
            onClick={() => void changeInstallation("update")}>
            {t("agentAccess.onboarding.updateSkill")}
          </Button>
        )}
        <Button type="button" size="sm" variant="outline" aria-haspopup="dialog"
          disabled={disabled || !snapshot || failed || changing} onClick={onOpen}>
          {t(snapshot?.installedRoot ? "agentAccess.onboarding.changeSkillDirectory" : "agentAccess.onboarding.addSkill")}
        </Button>
        {installedRoot && (
          <Button type="button" size="sm" variant="destructive" disabled={disabled || failed || changing}
            onClick={() => void changeInstallation("remove")}>
            {t("agentAccess.onboarding.removeSkill")}
          </Button>
        )}
      </ItemActions>
    </Item>
  );
}

export function AgentSkillSetting({ disabled }: { disabled: boolean }) {
  const { snapshot, failed } = useSkillSnapshot(true);
  const [open, setOpen] = useState(false);
  useEffect(() => { if (disabled) setOpen(false); }, [disabled]);
  return (
    <>
      <AgentSkillRow disabled={disabled} snapshot={snapshot} failed={failed} showPath onOpen={() => setOpen(true)} />
      {open && !disabled && snapshot && <AgentSkillDialog snapshot={snapshot} close={() => setOpen(false)} />}
    </>
  );
}

export function AgentSkillDialog({ snapshot, close }: { snapshot: SkillSnapshot; close: () => void }) {
  const { t } = useTranslation("tunnel");
  const [chosenRoot, setChosenRoot] = useState<string | null>();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const choose = useRef<HTMLButtonElement>(null);
  const chooseLabel = t("agentAccess.onboarding.chooseSkillDirectory");
  const previous = snapshot.installedRoot;
  const targetRoot = chosenRoot === undefined && previous !== snapshot.defaultRoot
    ? previous
    : chosenRoot ?? null;
  const destination = targetRoot ?? snapshot.defaultRoot;
  const moved = previous && destination !== previous;
  const sameLocation = snapshot.status === "installed" && destination === previous;

  async function pickDirectory() {
    setPending(true);
    setError("");
    try {
      const root = await pickAgentSkillDirectory(destination);
      if (root) setChosenRoot(root);
    } catch (failure) {
      setError(skillError(failure));
    } finally {
      setPending(false);
    }
  }

  async function install() {
    setPending(true);
    setError("");
    try {
      const result = await installAgentSkill(targetRoot);
      close();
      toast.add({
        title: t("agentAccess.onboarding.skillInstalled"),
        description: t("agentAccess.onboarding.skillReload"),
      });
      if (result.retainedPrevious) {
        toast.add({
          title: t("agentAccess.onboarding.skillPreviousKept", { path: result.retainedPrevious }),
          timeout: 0,
        });
      }
    } catch (failure) {
      setError(skillError(failure));
    } finally {
      setPending(false);
    }
  }

  return (
    <Modal
      title={t(previous ? "agentAccess.onboarding.changeSkillDirectory" : "agentAccess.onboarding.addSkill")}
      initialFocus={choose}
      close={() => { if (!pending) close(); }}
    >
      <div className="grid min-w-0 gap-2" aria-busy={pending}>
        <p className="text-sm font-medium">{t("agentAccess.onboarding.skillDestination")}</p>
        <div className="flex min-w-0 items-center gap-2 rounded-md bg-muted py-1 ps-3 pe-1">
          {destination ? (
            <code dir="ltr" className="min-w-0 flex-1 select-text wrap-anywhere text-xs">
              {skillFile(destination)}
            </code>
          ) : <span className="min-w-0 flex-1 text-xs text-muted-foreground">{t("agentAccess.onboarding.skillUnavailable")}</span>}
          <Button type="button" size="icon-sm" variant="ghost" ref={choose}
            aria-label={chooseLabel} title={chooseLabel} disabled={pending} onClick={() => void pickDirectory()}>
            <FolderOpenIcon aria-hidden="true" />
          </Button>
        </div>
        {snapshot.defaultRoot && destination !== snapshot.defaultRoot && (
          <Button type="button" size="sm" variant="ghost" className="justify-self-start" disabled={pending}
            onClick={() => { setChosenRoot(null); setError(""); }}>
            {t("agentAccess.onboarding.useDefaultDirectory")}
          </Button>
        )}
        {error && <p role="alert" className="text-sm text-destructive">{t("agentAccess.onboarding." + error)}</p>}
      </div>
      <ModalActions>
        <Button type="button" variant="ghost" disabled={pending} onClick={close}>{t("cancel")}</Button>
        <Button type="button" disabled={pending || !destination || sameLocation}
          onClick={() => void install()}>
          {t(moved ? "agentAccess.onboarding.skillMigrate" : "agentAccess.onboarding.addSkill")}
        </Button>
      </ModalActions>
    </Modal>
  );
}
