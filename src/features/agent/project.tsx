import { useMemo, useState, useRef } from "react";
import { useTranslation } from "react-i18next";
import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import {
  CirclePlayIcon,
  ChevronRightIcon,
  FolderIcon,
  KeyRoundIcon,
  TriangleAlertIcon,
  Trash2Icon,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Modal, ModalActions } from "@/components/tunnel-form";
import { terminalClientId } from "@/features/terminal/client-id";
import { toast } from "@/components/ui/toast";
import { useProjectLog } from "./project-logs";
import { agentErrorMessage, projectActionKey } from "./agent-message";

const modes = ["read", "write", "build", "test"] as const;
export type TaskSpec = Record<(typeof modes)[number], boolean> & {
  name: string;
  roots: string[];
  minutes: number | null;
  tool: string;
};
type Endpoint = { name: string; user: string; address: string; port: number };
export type ProjectTask = {
  id: string;
  agent: string;
  owner: string;
  host: string;
  endpoint: Endpoint;
  spec: TaskSpec;
  control: string;
  pendingId?: string;
  runner?: string;
  remainingSeconds: number | null;
  files: string[];
  current?: { action: string; path: string };
  currentAge?: number;
  recent: {
    id: string;
    detail: { action: string; path?: string };
    status: string;
    code?: string;
    exitCode?: number;
  }[];
};
export type Risk = "normal" | "attention" | "danger";
export type TaskReview = { kind: "danger" | "hosts"; id: string };
export const useTaskDialog = create<{ dialog?: TaskReview }>(() => ({}));
export const openReview = (dialog: TaskReview) =>
  useTaskDialog.setState({ dialog });
export const closeReview = () => useTaskDialog.setState({ dialog: undefined });
export async function taskControl(control: Record<string, unknown>) {
  try {
    await invoke("agent_task_control", { control });
    return true;
  } catch (error) {
    toast.add({ type: "error", title: agentErrorMessage(error) });
    return false;
  }
}
export const endpointLabel = (h: Endpoint) =>
  `${h.name} · ${h.user}@${h.address}:${h.port}`;
export function RiskMark({
  risk,
  auth = false,
  iconOnly = false,
}: {
  risk: Risk;
  iconOnly?: boolean;
  auth?: boolean;
}) {
  const { t } = useTranslation("tunnel");
  const Icon =
    risk === "danger"
      ? Trash2Icon
      : risk === "attention"
        ? TriangleAlertIcon
        : auth
          ? KeyRoundIcon
          : CirclePlayIcon;
  return (
    <span
      className={`inline-flex items-center gap-1 text-xs font-medium ${risk === "danger" ? "text-destructive" : risk === "attention" ? "text-[var(--oria-color-warning)]" : "text-muted-foreground"}`}
    >
      <Icon aria-hidden="true" size={14} />
      <span className={iconOnly || risk !== "danger" ? "sr-only" : undefined}>
        {t(`agentAccess.${risk}`)}
      </span>
    </span>
  );
}
export function DangerDialog({
  title,
  label,
  paths,
  decide,
  changed,
  related,
}: {
  title: string;
  label: string;
  paths: string[];
  decide: (allow: boolean) => Promise<unknown>;
  changed?: string[];
  related?: string[];
}) {
  const { t } = useTranslation("tunnel");
  const reject = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const act = async (allow: boolean) => {
    setBusy(true);
    try {
      await decide(allow);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={title}
      description={label}
      close={closeReview}
      initialFocus={reject}
    >
      <RiskMark risk="danger" />
      {!!changed?.length && (
        <div className="text-sm">
          <strong>{t("agentAccess.changedTargets")}</strong>
          <pre className="whitespace-pre-wrap break-all">
            {changed.join("\n")}
          </pre>
        </div>
      )}
      <ul className="max-h-60 overflow-auto rounded-md border border-destructive/40 bg-destructive/5 p-2">
        {paths.map((p) => (
          <li key={p}>
            <code dir="ltr" className="break-all">
              {p}
            </code>
          </li>
        ))}
      </ul>
      {!!related?.length && (
        <div className="text-sm">
          <strong>{t("unlinkedServices", { ns: "commands" })}</strong>
          <ul>{related.map(service => <li key={service}>{service}</li>)}</ul>
        </div>
      )}
      <ModalActions>
        <Button
          disabled={busy}
          ref={reject}
          variant="outline"
          onClick={() => void act(false)}
        >
          {t("agentAccess.reject")}
        </Button>
        <Button
          disabled={busy}
          variant="destructive"
          onClick={() => void act(true)}
        >
          {t("agentAccess.deleteCount", { count: paths.length })}
        </Button>
      </ModalActions>
    </Modal>
  );
}
export function Extension({
  before,
  after,
}: {
  before: TaskSpec;
  after: TaskSpec;
}) {
  const { t } = useTranslation("tunnel");
  return (
    <ul className="text-xs">
      {after.roots
        .filter((p) => !before.roots.includes(p))
        .map((p) => (
          <li key={p} className="break-all">
            + {p}
          </li>
        ))}
      {modes
        .filter((m) => after[m] && !before[m])
        .map((m) => (
          <li key={m}>+ {t("agentAccess." + m)}</li>
        ))}
      {after.minutes !== before.minutes && (
        <li>
          {t("agentAccess.minutes")} · {before.minutes ?? t("commands:review.unlimited")} → {after.minutes ?? t("commands:review.unlimited")}
        </li>
      )}
    </ul>
  );
}
export function TaskActions({ task }: { task: ProjectTask }) {
  const { t } = useTranslation("tunnel");
  const [busy, setBusy] = useState(false);
  const active = task.control === "active";
  if (!active && !(task.control === "taken_over" && task.current)) return null;
  async function act(action: "takeover" | "revoke") {
    setBusy(true);
    try {
      await taskControl(
        action === "takeover"
          ? { action, id: task.id, client: terminalClientId() }
          : { action, id: task.id },
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-1">
      {active && (
        <Button
          variant="outline"
          size="sm"
          disabled={busy}
          onClick={() => void act("takeover")}
        >
          {t("agentAccess.takeover")}
        </Button>
      )}
      <Button
        variant="ghost"
        size="sm"
        disabled={busy}
        onClick={() => void act("revoke")}
      >
        {t("agentAccess.stopTask")}
      </Button>
    </div>
  );
}

export function TaskRecord({ task }: { task: ProjectTask }) {
  const { t } = useTranslation("tunnel");
  const [expanded, setExpanded] = useState(false);
  const { spec } = task;
  const recent = task.recent.filter(
    (r) =>
      ["build", "test"].includes(r.detail.action) || r.status !== "completed",
  );
  const root = spec.roots.length === 1 ? spec.roots[0] : undefined;
  const displayPath = (path: string) =>
    root && path.startsWith(root + "/") ? path.slice(root.length + 1) : path;
  return (
    <details
      className="group/record min-w-0 border-t border-border"
      onToggle={(event) => setExpanded(event.currentTarget.open)}
    >
      <summary className="flex cursor-pointer list-none items-center gap-2 rounded-sm py-2 text-sm focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
        <ChevronRightIcon
          aria-hidden="true"
          className="size-4 shrink-0 text-muted-foreground group-open/record:rotate-90"
        />
        <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
          {spec.name}
        </span>
        <Badge variant="secondary">{t("agentAccess." + task.control)}</Badge>
      </summary>
      <div className="grid min-w-0 gap-3 pb-3 text-xs">
        <div className="grid min-w-0 gap-1 text-muted-foreground">
          {spec.roots.map((path) => (
            <div key={path} className="flex min-w-0 items-start gap-2">
              <FolderIcon aria-hidden="true" className="size-3.5 shrink-0" />
              <code dir="ltr" className="min-w-0 [overflow-wrap:anywhere]">
                {path}
              </code>
            </div>
          ))}
          <span>
            {modes
              .filter((m) => spec[m])
              .map((m) => t("agentAccess." + m))
              .join(" · ")}
          </span>
          {(spec.build || spec.test) && (
            <span>
              {t("agentAccess.runner")} ·{" "}
              {task.runner || t("agentAccess.noRunner")}
            </span>
          )}
        </div>
        {task.current && (
          <div className="flex min-w-0 flex-wrap gap-x-2">
            <strong>{t(projectActionKey(task.current.action))}</strong>
            <span>{t("agentAccess.active")}</span>
            {!spec.roots.includes(task.current.path) && (
              <code className="min-w-0 [overflow-wrap:anywhere]" dir="ltr">
                {displayPath(task.current.path)}
              </code>
            )}
          </div>
        )}
        {recent.length > 0 && (
          <ul className="min-w-0 divide-y divide-border">
            {recent.map((r) => (
              <li key={r.id} className="grid min-w-0 gap-1 py-1.5">
                <div className="flex flex-wrap items-baseline justify-between gap-x-3">
                  <span>{t(projectActionKey(r.detail.action))}</span>
                  <span
                    className={
                      r.status === "error"
                        ? "text-destructive"
                        : "text-muted-foreground"
                    }
                  >
                    {t(
                      "agentAccess." +
                        (r.status === "unknown" &&
                        task.control === "revoked" &&
                        ["build", "test"].includes(r.detail.action)
                          ? "stopUnknown"
                          : r.status),
                    )}
                    {r.exitCode != null &&
                      ` · ${t("exitCode", { ns: "commands" })} ${r.exitCode}`}
                  </span>
                </div>
                {r.code && (
                  <span className="[overflow-wrap:anywhere] text-muted-foreground">
                    {agentErrorMessage(r.code)}
                  </span>
                )}
                {r.detail.path && !spec.roots.includes(r.detail.path) && (
                  <code
                    dir="ltr"
                    className="[overflow-wrap:anywhere] text-muted-foreground"
                  >
                    {displayPath(r.detail.path)}
                  </code>
                )}
              </li>
            ))}
          </ul>
        )}
        {task.files.length > 0 && (
          <details>
            <summary className="cursor-pointer">
              {t("agentAccess.changedFiles")} ({task.files.length})
            </summary>
            <ul className="mt-1 space-y-1">
              {task.files.map((path) => (
                <li key={path}>
                  <code dir="ltr" className="[overflow-wrap:anywhere]">
                    {displayPath(path)}
                  </code>
                </li>
              ))}
            </ul>
          </details>
        )}
        {expanded && <TaskOutput taskId={task.id} />}
        <TaskActions task={task} />
      </div>
    </details>
  );
}

function TaskOutput({ taskId }: { taskId: string }) {
  const { t } = useTranslation("tunnel");
  const log = useProjectLog(taskId);
  const text = useMemo(
    () => log && new TextDecoder("utf-8", { ignoreBOM: true }).decode(log.bytes),
    [log],
  );
  if (!log || !text) return null;

  return (
    <div className="grid min-w-0 gap-1">
      <span className="font-medium">{t("output", { ns: "commands" })}</span>
      <pre
        role="region"
        aria-label={t("output", { ns: "commands" })}
        tabIndex={0}
        className="max-h-40 min-w-0 overflow-y-auto whitespace-pre-wrap rounded-md bg-muted p-2 font-mono [overflow-wrap:anywhere]"
      >
        {log.base > 0 ? "…\n" : ""}
        {text}
      </pre>
    </div>
  );
}
