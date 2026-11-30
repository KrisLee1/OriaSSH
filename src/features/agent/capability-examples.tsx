import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Columns3Icon,
  FilesIcon,
  FolderUpIcon,
  ListChecksIcon,
  NetworkIcon,
  PaintbrushIcon,
  PauseIcon,
  PlayIcon,
  ServerIcon,
  SquareTerminalIcon,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { CodeBlockCopyButton } from "@/components/ui/code-block";
import { Item, ItemTitle } from "@/components/ui/item";

const lanes = [
  [
    ["hosts", ServerIcon],
    ["upload", FolderUpIcon],
    ["layout", Columns3Icon],
    ["test", ListChecksIcon],
  ],
  [
    ["forward", NetworkIcon],
    ["read", FilesIcon],
    ["terminal", SquareTerminalIcon],
    ["theme", PaintbrushIcon],
  ],
] as const;

export function CapabilityExamples({
  command,
  link,
  onInstall,
}: {
  command: string;
  link?: "ready" | "install" | "occupied" | null;
  onInstall: () => Promise<void>;
}) {
  const { t } = useTranslation("tunnel");
  const [paused, setPaused] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [installFailed, setInstallFailed] = useState(false);
  async function install() {
    setInstalling(true);
    setInstallFailed(false);
    try {
      await invoke("install_cli_link");
    } catch {
      setInstallFailed(true);
    } finally {
      await onInstall();
      setInstalling(false);
    }
  }
  const playback = t(
    paused ? "agentAccess.examples.play" : "agentAccess.examples.pause",
  );
  return (
    <Item
      className="agent-examples grid min-w-0 gap-2 rounded-none border-0"
      data-paused={paused}
    >
      <div className="flex min-w-0 items-center justify-between gap-2">
        <ItemTitle>{t("agentAccess.examples.title")}</ItemTitle>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          className="agent-examples-playback"
          aria-label={playback}
          title={playback}
          onClick={() => setPaused(!paused)}
        >
          {paused ? (
            <PlayIcon aria-hidden="true" />
          ) : (
            <PauseIcon aria-hidden="true" />
          )}
        </Button>
      </div>
      <div className="agent-examples-field">
        {lanes.map((lane) => (
          <div className="agent-examples-track" key={lane[0][0]}>
            {[false, true].map((copy) => (
              <ul
                key={String(copy)}
                aria-hidden={copy || undefined}
                className="agent-examples-group"
              >
                {lane.map(([key, Icon]) => (
                  <li key={key} className="agent-example">
                    <Icon aria-hidden="true" />
                    {t("agentAccess.examples." + key)}
                  </li>
                ))}
              </ul>
            ))}
          </div>
        ))}
      </div>
      <div className="flex items-center gap-1 text-xs text-muted-foreground">
        <SquareTerminalIcon className="size-3.5" aria-hidden="true" />
        <code className="select-all font-mono" dir="ltr">
          {command}
        </code>
        {link === "install" ? (
          <Button
            type="button"
            size="xs"
            variant="outline"
            disabled={installing}
            onClick={() => void install()}
          >
            {t("agentAccess.examples.install")}
          </Button>
        ) : link === "occupied" ? (
          <span>{t("agentAccess.examples.occupied")}</span>
        ) : (
          <CodeBlockCopyButton
            value={command}
            title={t("copyCommand", { ns: "terminal" })}
          />
        )}
      </div>
      {installFailed && link === "install" && (
        <p role="status" className="text-xs text-muted-foreground">
          {t("agentAccess.examples.retry")}
        </p>
      )}
    </Item>
  );
}
