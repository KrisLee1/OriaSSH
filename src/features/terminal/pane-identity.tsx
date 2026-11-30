import type { ReactNode } from "react";
import { RotateCwIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { formatUiError } from "@/lib/ui-message";
import type { TerminalSession } from "@/types";
import { terminalStateTone } from "./terminal-model";

export function PaneIdentity({
  session,
  busy,
  retryProfile,
  reachableAt,
  reconnect,
  grip,
  closeButton,
  agentActions,
}: {
  session: TerminalSession;
  busy: boolean;
  retryProfile: boolean;
  reachableAt?: number;
  reconnect: () => void;
  grip: ReactNode;
  closeButton: ReactNode;
  agentActions?: ReactNode;
}) {
  const { t, i18n } = useTranslation("terminal");
  const retry = retryProfile
    ? t("retryAuth", { ns: "commands" })
    : t("reconnect");
  const identity =
    grip && session.label !== session.endpoint
      ? session.label + " · " + session.endpoint
      : session.endpoint;
  const error = session.error && formatUiError(session.error, t);
  return (
    <div className="terminal-identity">
      {grip}
      {grip && (
        <span
          className="terminal-tab-indicator"
          data-tone={terminalStateTone(session)}
          aria-hidden="true"
        />
      )}
      <code title={identity}>{identity}</code>
      <span
        className={session.serviceId ? "terminal-session-notice" : "sr-only"}
        role="status"
      >
        {session.serviceId && session.phase === "running"
          ? t("phase.foreground-running", { ns: "commands" })
          : t(`phase.${session.phase}`)}
      </span>
      {reachableAt !== undefined && (
        <span
          className="terminal-session-notice"
          title={`${t("service.checkedAt", { ns: "commands" })} ${new Date(reachableAt).toLocaleString(i18n.resolvedLanguage)}`}
        >
          {t("target-reachable", { ns: "tunnel" })}
        </span>
      )}
      {session.phase !== "timedOut" &&
        (session.exitCode !== null || session.exitSignal) && (
          <span className="terminal-session-notice">
            {session.exitCode !== null
              ? `${t("exitCode")}: ${session.exitCode}`
              : ""}
            {session.exitSignal ? ` · ${session.exitSignal}` : ""}
          </span>
        )}
      {error && (
        <span
          className="terminal-session-notice text-destructive"
          title={error}
        >
          {session.error === "remoteUnknown" ? t("remoteUnknownShort") : error}
        </span>
      )}
      {session.finishedAt !== null && (
        <Button
          type="button"
          size="icon-xs"
          variant="ghost"
          aria-label={retry}
          title={retry}
          disabled={busy}
          onClick={reconnect}
        >
          <RotateCwIcon aria-hidden="true" />
        </Button>
      )}
      {agentActions}
      {closeButton}
    </div>
  );
}
