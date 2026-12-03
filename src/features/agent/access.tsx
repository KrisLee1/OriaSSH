import { ServerIcon, ServerPlusIcon } from "lucide-react";
import { serviceActionLabel } from "@/features/commands/command-model";
import { directProtocols } from "@/features/commands/direct-protocol";
import { activityResourceIcon, type ActivityTarget } from "./activity-icon";
import type { Snapshot } from "@/types";
import { useObservedCommands } from "@/features/terminal/observed-command";
import { requestAction, runtimeAction, type ActivityOutcome } from "./activity-caption";
import { ActivityLine, type ActivityWait } from "./activity-line";
import { Trace } from "@/components/ui/trace";
import { Progress } from "@/components/ui/progress";
import { ServiceReview } from "@/features/commands/service-review";
import type { DirectProtocol, PresetAction, ServiceControl, ServiceProtocol } from "@/types";
import { displayCommand } from "./command-display";
import { ConnectionIcon } from "@/features/tunnels/connection-icon";
import {
  resolvedLogin,
} from "@/features/hosts/login-identities";
import { RemoteFolderPicker } from "@/features/files/remote-folder-picker";
import { HostIcon } from "@/features/hosts/host-icon";
import { AccountDelegation } from "./account-delegation";
import { CapabilityExamples, CliLinkAction } from "./capability-examples";
import {
  AgentPromptRow,
  AgentSkillDialog,
  AgentSkillRow,
  AgentSkillSetting,
  refreshAgentSkill,
  useSkillSnapshot,
} from "./onboarding";
import { PageEmptyState } from "@/components/page-empty-state";
import "./agent-access.css";
import { useAgentThemeQueue } from "./theme";
import {
  agentErrorMessage,
  agentServiceActionLabel,
  projectActionKey,
} from "./agent-message";
import {
  projectLogCursors,
  receiveProjectLogs,
  type ProjectLogUpdate,
} from "./project-logs";
import {
  BotMessageSquareIcon,
  FolderIcon,
  MonitorIcon,
  PlusIcon,
  XIcon,
  BoltIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  InfoIcon,
} from "lucide-react";
import {
  SettingsAction,
  SettingsSection,
  panelClassName,
} from "@/components/settings/settings-section";
import {
  Item,
  ItemContent,
  ItemDescription,
  ItemTitle,
  ItemActions,
  ItemGroup,
} from "@/components/ui/item";

import {
  Select,
  SelectTrigger,
  SelectValue,
  SelectContent,
  SelectItem,
} from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@/components/ui/tabs";
import { sanitizeStaticSvg } from "@/lib/markdown/safe-svg";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";
import {
  Popover,
  PopoverTrigger,
  PopoverContent,
  PopoverTitle,
} from "@/components/ui/popover";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Switch } from "@/components/ui/switch";
import { toast } from "@/components/ui/toast";
import { desktop } from "@/lib/bridge";
import { AuthenticationField } from "@/features/hosts/authentication-field";
import { Modal, ModalActions } from "@/components/tunnel-form";
import type { Host } from "@/types";

import {
  useTaskDialog,
  closeReview,
  openReview,
  RiskMark,
  DangerDialog,
  TaskActions,
  TaskRecord,
  Extension,
  endpointLabel,
  taskControl,
  type TaskSpec,
  type ProjectTask,
  type Risk,
} from "./project";

const generalGroups = [
  {
    title: "configuration",
    caps: ["create", "host", "service", "forward", "delete", "servicecommands"],
  },
  { title: "canvasAccess", caps: ["canvas", "localcanvas"] },
  { title: "appearanceAccess", caps: ["themeread", "themecreate", "themeedit", "themedelete", "themeswitch"] },
] as const;
const commandGroup = { title: "commandAccess", caps: ["query", "exec", "execrisk"] } as const;
const terminalGroup = { title: "shellAccess", caps: ["terminalopen", "terminalattach", "terminalread", "terminalsend", "terminalexecute", "terminalclose"] } as const;
const sshGroups = [
  commandGroup,
  terminalGroup,
  { title: "serviceActionAccess", caps: ["runservice"] },
  {
    title: "projectAccess",
    caps: ["develop", "fileread", "filewrite", "filedelete"],
  },
  { title: "transferAccess", caps: ["upload", "download"] },
  {
    title: "forwardServices",
    caps: [
      "runlocal",
      "runremote",
      "rundynamic",
      "openservice",
      "openproxybrowser",
    ],
  },
] as const;
const localGroups = [
  commandGroup,
  terminalGroup,
  { title: "localFileAccess", caps: ["fileread", "filewrite", "filedelete"] },
] as const;
type Group = (typeof generalGroups)[number] | (typeof sshGroups)[number] | (typeof localGroups)[number];
type Permission = Group["caps"][number];
type Capability = Exclude<Permission, "create">;

function PermissionGroups({ agent, host, account, local = false, ssh = !!host }: {
  agent: Agent;
  host?: Host;
  account?: AccountPolicy;
  local?: boolean;
  ssh?: boolean;
}) {
  const groups = local ? localGroups : ssh ? sshGroups : generalGroups;
  return (
    <div className={panelClassName} data-agent-permissions={local ? "local" : account ? "account" : host ? "host" : ssh ? "default" : "software"}>
      {groups.map((group) => (
        <PermissionGroup key={group.title} {...{ group, agent, host, account, local, ssh }} />
      ))}
    </div>
  );
}

function PermissionGroup({ agent, host, account, group, ssh, local }: {
  agent: Agent;
  host?: Host;
  account?: AccountPolicy;
  group: Group;
  ssh: boolean;
  local: boolean;
}) {
  const { t } = useTranslation("tunnel");
  const [open, setOpen] = useState(false);
  const id = useId();
  const [riskReview, setRiskReview] = useState<{ cap: Permission; revision: number; preview: string }>();
  const cancel = useRef<HTMLButtonElement>(null);
  const saving = useAccess((s) => s.saving);
  const inventory = group.title === "configuration" ? "configInventory" : group.title === "canvasAccess" ? "canvasInventory" : undefined;
  const available: readonly Permission[] = group.caps;
  const target = { agent: agent.id, host: host?.id };
  const effective = (cap: Permission) => (
    (local ? agent.effectiveLocal[cap] : undefined) ??
    account?.effectiveModes[cap] ??
    (host ? agent.effectiveSsh[host.id]?.[cap as Capability] : (ssh ? agent.sshDefaults : agent.effectiveGeneral)[cap]) ??
    "deny"
  );
  const explicit = (cap: Permission) => local ? agent.localModes[cap] : account
    ? account.modes[cap]
    : host ? agent.hosts[host.id]?.[cap as Capability]
      : cap === "create" ? agent.createOverride : agent.generalModes[cap];
  const exposed = local ? [] : agent.exposedForwards.filter(rule => !host || rule.host === host.id);
  const count = available.filter(cap => effective(cap) !== "deny").length;
  const mixed = count > 0 && count < available.length;
  const title = t("agentAccess." + group.title);
  const disabled = host && (agent.visibility[host.id]?.mode === "deny" || account?.mode === "deny");
  const submit = (cap: Permission, mode: Mode | null, preview = agent.permissionPreview, revision?: number) => local
    ? edit("localPermission", { agent: agent.id, cap, mode, preview }, revision)
    : account
    ? edit("accountPermission", { ...target, login: account.id, cap, mode, preview }, revision)
    : edit("permission", { ...target, cap, mode, preview }, revision);

  const permissionLabel = (cap: Permission) => t(
    local && group.title === "localFileAccess"
      ? "agentAccess.localFileLabels." + cap
      : "agentAccess." + cap,
  );

  return (
    <div>
      <Item className="flex-nowrap rounded-none border-0">
        <button
          type="button"
          className="flex min-w-0 flex-1 items-center gap-2 rounded-sm text-start text-sm font-medium focus-visible:outline-solid focus-visible:outline-ring"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
        >
          <ChevronRightIcon aria-hidden="true" className={open ? "size-4 shrink-0 rotate-90 text-muted-foreground" : "size-4 shrink-0 text-muted-foreground"} />
          {title}
        </button>
        <ItemActions>
          {mixed && <span className="text-xs tabular-nums text-muted-foreground">{count}/{available.length}</span>}
          {!account && !local && (
            <Checkbox
              className="border-muted-foreground/50 data-indeterminate:border-primary data-indeterminate:text-primary"
              aria-label={title}
              checked={count === available.length}
              indeterminate={mixed}
              disabled={saving || disabled}
              onCheckedChange={() => void edit("group", { ...target, caps: available, enabled: count !== available.length })}
            />
          )}
        </ItemActions>
      </Item>
      <div id={id} hidden={!open} className="bg-muted/30 ps-4">
        {open && available.map((cap) => {
          const danger = requiresConfirmation(cap) || exposed.some(rule => rule.cap === cap);
          const description = local
            ? t("agentAccess.localPermissionDescriptions." + cap, { defaultValue: "" }) || undefined
            : group.title === "commandAccess" || group.title === "shellAccess" || cap === "runservice"
              ? t("agentAccess.permissionDescriptions." + cap)
              : undefined;
          const mode = effective(cap);
          const override = explicit(cap);
          const inheritedFrom = account ? account.sources[cap] === "host" ? "host" : "default"
            : host ? agent.hostPresets[host.id] ? "preset" : "default" : "mode";
          return (
            <ModeField
              key={cap}
              name={permissionLabel(cap)}
              value={mode}
              selectedMode={override ?? undefined}
              inherited={!override}
              inheritFrom={t("agentAccess.permissionOrigin." + inheritedFrom)}
              source={override ? t("agentAccess.permissionOrigin.custom") : undefined}
              reset={() => void submit(cap, null)}
              description={description}
              danger={danger}
              askLabel={cap === "develop" ? t("agentAccess.byDirectory") : undefined}
              disabled={disabled}
              update={(value) => {
                if (value === "allow" && danger) {
                  const revision = useAccess.getState().data?.revision;
                  if (revision != null) setRiskReview({ cap, revision, preview: agent.permissionPreview });
                } else {
                  void submit(cap, value);
                }
              }}
            />
          );
        })}
        {riskReview && (
          <Modal
            title={t("agentAccess.allow") + " · " + permissionLabel(riskReview.cap)}
            description={[agent.name, local ? t("local") : host?.name, account?.user].filter(Boolean).join(" · ")}
            initialFocus={cancel}
            close={() => setRiskReview(undefined)}
          >
            <p className="text-sm text-destructive">
              {local && ["execrisk", "terminalexecute"].includes(riskReview.cap)
                ? t("agentAccess.localExecutionRisk")
                : t("agentAccess.permissionRisks." + (["runremote", "runlocal"].includes(riskReview.cap) ? "forward" : riskReview.cap))}
            </p>
            <ModalActions>
              <Button ref={cancel} variant="ghost" onClick={() => setRiskReview(undefined)}>{t("cancel")}</Button>
              <Button disabled={saving} variant="destructive" onClick={async () => {
                if (await submit(riskReview.cap, "allow", riskReview.preview, riskReview.revision)) setRiskReview(undefined);
              }}>{t("agentAccess.allow")}</Button>
            </ModalActions>
          </Modal>
        )}
        {open && inventory && (
          <ModeField
            name={t("agentAccess." + inventory)}
            value={agent.inventoryModes?.[inventory] ?? agent.inventoryDefaults?.[inventory] ?? "ask"}
            inherited={!agent.inventoryModes?.[inventory]}
            inheritFrom={t("agentAccess.permissionOrigin.mode")}
            source={agent.inventoryModes?.[inventory] && t("agentAccess.permissionOrigin.custom")}
            reset={() => void edit("inventoryMode", { agent: agent.id, inventory, mode: null })}
            update={mode => void edit("inventoryMode", { agent: agent.id, inventory, mode })}
          />
        )}
      </div>
    </div>
  );
}
type Inventory = "canvasInventory" | "configInventory";
type Mode = "deny" | "ask" | "allow";
const presets = ["prompt", "highRisk", "readOnly", "full"] as const;
type Preset = (typeof presets)[number];
const requiresConfirmation = (cap: Permission) =>
  ["delete", "filedelete", "execrisk", "terminalexecute", "runremote", "themedelete"].includes(cap);
const isHighRiskCommand = (cap: string | undefined) => cap === "execrisk" || cap === "terminalexecute";
export interface RuntimeScope {
  cap: Capability;
  decision?: {
    reason: "review_required" | "directory_required" | "policy_requires_approval" | "scope_required" | "allowed";
    rule: "account" | "host" | "default" | "local";
  };
  resource: {
    name: string;
    position?: { x: number; y: number };
    serviceUrl?: string;
    proxyAddress?: string;
    proxyBrowser?: string;
    project?: TaskSpec;
    workspace?: boolean;
    directoryGranted?: boolean;
    kind?: string;
    bindAddress?: string;
    bindPort?: number;
    targetHost?: string;
    targetPort?: number;
    label?: string;
    root?: string;
    path?: string;
    paths?: string[];
    command?: string;
    argv?: string[];
    cwd?: string;
    localTarget?: boolean;
    local?: string;
    remote?: string;
    source?: string;
    destination?: string;
    portEdit?: {
      rule: string;
      end: "local" | "host";
      placement: { side: string; offset: number } | null;
    };
    sourceRoute?: RuntimeScope["route"];
    session?: string;
    terminalAction?: "open" | "attach" | "read" | "stage" | "execute" | "close";
    input?: { line?: string; execute?: string; key?: string; draft?: { command: string } };
    kindOfFileOp?: "list" | "read";
    offset?: number;
    size?: number;
    sha256?: string;
    expected?: string;
    conflict?: boolean;
    externalListener?: boolean;
    action?: string;
    revision?: string;
    hostTest?: boolean;
    fileMutation?: "mkdir" | "rename";
    renameTo?: string;
    workflow?: {
      forwardId: string;
      kind: string;
      bindAddress: string;
      bindPort: number;
      targetHost: string;
      targetPort: number;
      status?: string;
      health?: string;
      route: RuntimeScope["route"];
    };
  };
  route: { name: string; user: string; address: string; port: number }[];
}
interface LoginChoice {
  id: string;
  user: string;
  label: string;
}
interface Summary {
  inventory?: "configInventory" | "canvasInventory" | "addDiscoveredHosts";
  hostAlias?: string | null;
  loginSwitch?: { from: LoginChoice; to: LoginChoice };
  taskName?: string;
  taskId?: string;
  runtime?: RuntimeScope;
  desktopReview?: DesktopReview;
  protocolChanges?: {
    service?: ProtocolChange<DirectProtocol>;
    forward?: ProtocolChange<ServiceProtocol>;
  };
  affected: {
    services: { id: string; name: string }[];
    forwards: { id: string; name: string; bindAddress?: string; bindPort?: number; running?: { user: string } }[];
    unlinkedServices?: { id: string; name: string }[];
  } | null;
  target: { name: string; address: string; port: number; user: string } | null;
  changes: {
    hostId?: string;
    host?: {
      name?: string;
      appearance?: Host["appearance"];
      address?: string;
      user?: string;
      port?: number;
    };
    service?: {
      appearance?: Host["appearance"];
      name?: string;
      port?: number;
      id?: string;
      commands?: PresetAction[];
      control?: ServiceControl;
      previous?: { name: string; actions: PresetAction[]; control: ServiceControl; noLocalEnvironment: boolean };
      removeCommands?: string[];
    };
    forward?: {
      appearance?: Host["appearance"];
      name?: string;
      kind?: string;
      bindAddress: string;
      bindPort: number;
      targetHost: string;
      targetPort: number;
      serviceId?: string;
      serviceIds?: string[];
      id?: string;
    };
    delete?: { kind: "host" | "service" | "forward"; id: string };
  };
}
export interface AccountPolicy {
  configured: boolean;
  managed: boolean;
  managedRouteChanged?: boolean;
  serviceAccess: boolean;
  managedRoute?: RuntimeScope["route"] | null;
  id: string;
  user: string;
  label?: string;
  mode: Mode;
  transit: boolean;
  canDelegateTerminal: boolean;
  modes: Partial<Record<Permission, Mode>>;
  effectiveModes: Partial<Record<Permission, Mode>>;
  sources: Partial<Record<Permission, "account" | "host" | "default">>;
  fixedCommands: { argv: string[] }[];
  serviceActions: Record<string, Record<string, Mode>>;
  effectiveServiceActions?: Record<string, Record<string, Mode>>;
  directories: string[];
}
interface HostAccountPolicy {
  configured: boolean;
  defaultLogin: string | null;
  accounts: AccountPolicy[];
  services: { id: string; name: string; actions: { id: string; label: string }[] }[];
}
export interface Agent {
  supportsManagedAccounts: boolean;
  directories?: Record<string, string[]>;
  projectRoots?: Record<string, string[]>;
  roots?: Record<string, string[]>;
  writeRoots?: Record<string, string[]>;
  defaultPreset?: Preset | null;
  softwarePreset: Preset;
  sshPreset: Preset;
  hostPresets: Record<string, Preset>;
  accountPolicies: Record<string, HostAccountPolicy>;
  visibility: Record<string, { mode: Mode; explicit: boolean }>;
  effectiveGeneral: Partial<Record<Permission, Mode>>;
  sshDefaults: Partial<Record<Permission, Mode>>;
  effectiveHostDefault: Mode;
  unifiedSsh: boolean;
  permissionPreview: string;
  exposedForwards: {host: string; cap: Permission}[];
  effectiveSsh: Record<string, Partial<Record<Capability, Mode>>>;
  localDirectories: string[];
  localAccess: Mode;
  effectiveLocal: Partial<Record<Permission, Mode>>;
  localModes: Partial<Record<Permission, Mode>>;
  localPreset: Preset | null;
  localFixedCommands: { argv: string[] }[];
  createOverride: Mode | null;
  inventoryModes?: Partial<Record<Inventory, Mode>>;
  inventoryDefaults?: Record<Inventory, Mode>;
  icon?: string;
  generalModes: Partial<Record<Capability, Mode>>;
  id: string;
  name: string;
  hosts: Record<string, Partial<Record<Capability, Mode>>>;

}
export interface Pending {
  activityTarget?: ActivityTarget | null;
  owner?: string;
  id: string;
  name: string;
  kind: "pair" | "approval" | "auth" | "task" | "hosts";
  adding?: boolean;
  forwardName?: string;
  operationCapability?: Capability;
  serviceConsent?: RuntimeScope["resource"] & { protocol?: string; startForward?: boolean; forwardName?: string };
  project?: { host: string; spec: TaskSpec };
  fixedHosts?: boolean;
  alias?: string | null;
  routineOnce?: boolean;
  readScope?: "hosts" | "logins" | "forwardStatus";
  candidates?: (NonNullable<Summary["target"]> & {
    id: string;
    jumps?: NonNullable<Summary["target"]>[];
    accountChoices?: (LoginChoice & { canRemember?: boolean })[];
    selectedLogin?: string;
  })[];
  canRemember?: boolean;
  allHosts?: boolean;
  settingScopes?: Permission[];
  risk: Risk;
  taskId?: string;
  taskName?: string;
  paths?: string[];
  changed?: string[];
  overwrite?: { path: string; version: string; bytes: number };
  extension?: TaskSpec;
  previous?: TaskSpec;
  target?: NonNullable<Summary["target"]>;
  prompt?: {
    nonce: string;
    hosts?: Host[];
    fingerprint?: string;
    endpoint?: string;
  };
  code?: string;
  summary?: Summary;
}
interface RunningOperation {
  outcome?: ActivityOutcome;
  activityTarget?: ActivityTarget | null;
  id: string;
  owner: string;
  name: string;
  age: number;
  phase: "starting" | "connecting" | "running" | "waiting_for_input" | "waiting_for_transfer";
  summary?: Summary;
  order?: number;
  detail?: { argv?: string[]; path?: string };
  verb?: string;
  configuration?: { action: string; name: string | null }[];
  bytes?: number | null;
  total?: number | null;
  transferPhase?: "paused" | "conflict";
}
interface ConfigActivity {
  ended?: (RunningOperation & {order: number}) | null;
  revision: number;
  items: Record<string, RunningOperation & { order: number }>;
}
type RecentCall = { call: RunningOperation; until: number };
interface AgentSnapshot {
  terminalOwners?: Record<string, string>;
  configActivity: ConfigActivity;
  running: RunningOperation[];
  sshHostIds: string[];
  canvasQueue?: string[];
  themeQueue?: string[];
  startCommand: string;
  cliLink?: "ready" | "install" | "occupied" | null;
  available: boolean;
  enabled: boolean;
  revision: number;
  settingsRevision: number;
  agents: Agent[];
  pending: Pending[];
  tasks: ProjectTask[];
}
type AgentSnapshotResponse = Omit<AgentSnapshot, "agents" | "sshHostIds"> &
  Partial<Pick<AgentSnapshot, "agents" | "sshHostIds">> & {
    projectLogs: ProjectLogUpdate[];
  };
const useAccess = create<{
  data: AgentSnapshot | null;
  recentCalls: RecentCall[];
  configActivity: ConfigActivity;
  error: string;
  selected?: string;
  saving: boolean;
}>()(() => ({ data: null, recentCalls: [], configActivity: { revision: 0, items: {} }, error: "", saving: false }));
export function useTerminalAgents() {
  return useAccess(s => s.data?.enabled ? s.data.agents : undefined);
}
export function useAgentCliEnabled() {
  return useAccess(s => s.data?.enabled);
}
// Store transitions at event receipt, including starts and stops delivered in one
// React batch. Keep only the most recent display receipt per identity in memory.
function receiveActivity(next?: ConfigActivity) {
  const { configActivity: previous, recentCalls } = useAccess.getState();
  if (!next || next.revision < previous.revision || (next.revision === previous.revision && !next.ended)) return;
  const latest = new Map(recentCalls.map(item => [item.call.owner, item]));
  const call = next.ended;
  if (call?.verb && call.outcome && call.order > (latest.get(call.owner)?.call.order ?? -1))
    latest.set(call.owner, { call, until: Date.now() + 6000 });
  for (const active of Object.values(next.items)) {
    if (active.verb && active.order > (latest.get(active.owner)?.call.order ?? Infinity))
      latest.delete(active.owner);
  }
  useAccess.setState({ configActivity: next, recentCalls: [...latest.values()] });
}
let refreshing: Promise<void> | undefined;
let refreshPending = false;

async function refresh() {
  if (!desktop) return;
  refreshPending = true;
  refreshing ??= drainRefreshes();
  return refreshing;
}

async function drainRefreshes() {
  try {
    while (refreshPending) {
      refreshPending = false;
      await fetchAgentSnapshot();
    }
  } finally {
    refreshing = undefined;
  }
}

async function fetchAgentSnapshot() {
  const previous = useAccess.getState().data;
  try {
    const { agents, sshHostIds, projectLogs, ...snapshot } =
      await invoke<AgentSnapshotResponse>("agent_snapshot", {
        knownSettingsRevision: previous?.settingsRevision,
        projectLogCursors: projectLogCursors(),
      });
    const data = {
      ...snapshot,
      agents: agents ?? previous?.agents ?? [],
      sshHostIds: sshHostIds ?? previous?.sshHostIds ?? [],
    };
    receiveActivity(data.configActivity);
    useAccess.setState({ data, error: "", ...(data.enabled ? {} : { recentCalls: [] }) });
    receiveProjectLogs(projectLogs, new Set(data.tasks.map((task) => task.id)));
  } catch (e) {
    useAccess.setState({ error: String(e) });
  }
}
async function change(cmd: string, args: Record<string, unknown>) {
  try {
    await invoke(cmd, cmd === "agent_respond" ? { response: args } : args);
    return true;
  } catch (error) {
    toast.add({ type: "error", title: agentErrorMessage(error) });
    return false;
  } finally {
    await refresh();
  }
}
async function edit(
  op: string,
  fields: Record<string, unknown>,
  revision?: number,
) {
  const { data, saving } = useAccess.getState();
  if (!data || saving) return false;
  useAccess.setState({ saving: true });
  try {
    return await change("agent_edit", {
      revision: revision ?? data.revision,
      edit: { op, ...fields },
    });
  } finally {
    useAccess.setState({ saving: false });
  }
}

function CommandCard({
  command,
  description,
}: {
  command: string;
  description?: string;
}) {
  const { t } = useTranslation("tunnel");
  if (command.length > 80 || command.includes("\n")) {
    return (
      <details className="agent-command-fold">
        <summary>
          <code dir="ltr">$ {command.split("\n", 1)[0].slice(0, 80)}…</code>
          <span>{t("agentAccess.fullCommand")}</span>
        </summary>
        <div className="agent-command" dir="ltr" title={description}>
          <span aria-hidden="true">$</span>
          <code>{command}</code>
        </div>
      </details>
    );
  }
  return (
    <div className="agent-command" dir="ltr" title={description}>
      <span aria-hidden="true">$</span>
      <code>{command}</code>
    </div>
  );
}

function ProjectReviewScope({ spec, target, directory = false }: {
  spec: TaskSpec;
  target?: Summary["target"];
  directory?: boolean;
}) {
  const { t } = useTranslation("tunnel");
  const actions = (["read", "write", "build", "test"] as const)
    .filter(action => spec[action])
    .map(action => t("agentAccess." + action));
  return (
    <div className="grid min-w-0 gap-2 text-sm">
      {target && <span className="break-words text-muted-foreground">{endpointLabel(target)}</span>}
      {!directory && <strong className="break-words" dir="auto">{spec.name}</strong>}
      <ul className="grid min-w-0 gap-1" aria-label={t("agentAccess.directoryAccess")}>
        {spec.roots.map(root => (
          <li key={root} className="flex min-w-0 items-start gap-2 rounded-md bg-muted px-3 py-2">
            <FolderIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <code className="min-w-0 select-text wrap-anywhere" dir="ltr">{root}</code>
          </li>
        ))}
      </ul>
      <span className="text-xs text-muted-foreground">
        {actions.join(" · ")}
        {!directory && <>{spec.minutes != null && <> · {t("agentAccess.durationMinutes", { n: spec.minutes })}</>}
          {spec.tool && spec.tool !== "auto" && <> · <code dir="ltr">{spec.tool}</code></>}
        </>}
      </span>
    </div>
  );
}

function ScopeSummary({
  summary,
  compact = false,
}: {
  summary: Summary;
  compact?: boolean;
}) {
  const { t } = useTranslation("tunnel");
  if (summary.inventory)
    return (
      <span>
        {t("agentAccess." + summary.inventory)}
        {summary.hostAlias && (
          <>
            {" "}
            · <bdi>{summary.hostAlias}</bdi>
          </>
        )}
      </span>
    );
  if (summary.loginSwitch) {
    const { from, to } = summary.loginSwitch;
    const sameLabel = from.user === to.user && from.label === to.label;
    return (
      <div className="grid min-w-0 gap-1 break-words text-xs">
        {summary.target && (
          <span className="text-muted-foreground">
            {endpointLabel(summary.target)}
          </span>
        )}
        <dl className="grid gap-1">
          {(
            [
              ["currentSshLogin", from],
              ["targetSshLogin", to],
            ] as const
          ).map(([label, login]) => (
            <div key={label} className="flex min-w-0 flex-wrap gap-x-2">
              <dt className="text-muted-foreground">
                {t(`agentAccess.${label}`)}
              </dt>
              <dd className="min-w-0 break-all">
                {login.label && (
                  <>
                    <bdi>{login.label}</bdi> ·{" "}
                  </>
                )}
                <bdi>{login.user}</bdi>
                {sameLabel && <code dir="ltr"> · {login.id}</code>}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    );
  }
  if (summary.runtime) {
    const { cap, resource, route } = summary.runtime;
    const actionLabel = agentServiceActionLabel(resource.action, resource.label);
    if (resource.project) {
      return <ProjectReviewScope spec={resource.project} target={summary.target} directory={resource.workspace} />;
    }
    return (
      <div className="grid gap-1 break-words text-xs">
        {(!compact || resource.name) && (
          <strong>
            {!compact && t(`agentAccess.${cap}`)}
            {!compact && resource.name && " · "}
            {resource.name}
          </strong>
        )}
        {resource.position && (
          <span className="font-mono tabular-nums" dir="ltr">
            X {resource.position.x} · Y {resource.position.y}
          </span>
        )}
        {resource.proxyAddress && (
          <span>
            {resource.proxyBrowser} ·{" "}
            <code className="break-all" dir="ltr">
              {resource.proxyAddress}
            </code>
          </span>
        )}
        {resource.serviceUrl && (
          <code className="break-all" dir="ltr">
            {resource.serviceUrl}
          </code>
        )}
        {resource.portEdit && (
          <span>
            {resource.portEdit.rule} ·{" "}
            {t(resource.portEdit.end === "local" ? "local" : "host")} ·{" "}
            {resource.portEdit.placement
              ? `${t("agentAccess.edge_" + resource.portEdit.placement.side)} · ${Math.round(resource.portEdit.placement.offset * 100)}%`
              : t("agentAccess.auto")}
          </span>
        )}
        {resource.local || resource.source ? (
          <dl className="grid gap-1">
            {[
              [
                t("agentAccess.transferSource"),
                cap === "upload" && !resource.sourceRoute
                  ? t("local")
                  : (resource.sourceRoute ?? route)
                      .map(endpointLabel)
                      .join(" → "),
                resource.source ??
                  (cap === "upload" ? resource.local : resource.remote),
              ],
              [
                t("agentAccess.transferTarget"),
                cap === "download"
                  ? t("local")
                  : route.map(endpointLabel).join(" → "),
                resource.destination ??
                  (cap === "download" ? resource.local : resource.remote),
              ],
            ].map(([label, endpoint, path]) => (
              <div key={label}>
                <dt className="text-muted-foreground">
                  {label} · {endpoint}
                </dt>
                <dd className="break-all font-mono" dir="auto">
                  {path}
                </dd>
              </div>
            ))}
          </dl>
        ) : resource.localTarget ? (
          <span className="flex items-center gap-1 text-muted-foreground">
            <MonitorIcon aria-hidden="true" className="size-3.5" />
            {t("local")}
          </span>
        ) : (
          route.length > 0 && (
            <span className="break-all text-muted-foreground" dir="ltr">
              {route.map(endpointLabel).join(" → ")}
            </span>
          )
        )}
        {(cap === "terminalread" || cap === "terminalsend" || cap === "terminalexecute") && (
          <>
            <details>
              <summary>{t("agentAccess.details")}</summary>
              {t("agentAccess." + (resource.localTarget ? "localPermissionDescriptions." : "permissionDescriptions.") + cap)}
              {resource.session && <code dir="ltr" className="block break-all">{resource.session}</code>}
            </details>
            {resource.input && resource.terminalAction !== "close" && (
              <>
                <code
                  dir="ltr"
                  className="max-h-40 overflow-auto whitespace-pre-wrap break-all"
                >
                  {resource.input.execute !== undefined
                    ? resource.input.execute + " ↵"
                    : resource.input.draft?.command ?? resource.input.line ?? "[" + resource.input.key + "]"}
                </code>
              </>
            )}
          </>
        )}
        {resource.command && (
          <CommandCard
            description={t(resource.localTarget ? "agentAccess.localExecutionRisk" : "agentAccess.shellScope")}
            command={
              resource.argv ? displayCommand(resource.argv) : resource.command
            }
          />
        )}
        {resource.cwd && <code dir="ltr" className="break-all text-muted-foreground">{resource.cwd}</code>}
        {resource.workflow && (
          <div className="grid gap-1">
            <span>{t("service.connectForward", { ns: "commands" })} · {resource.workflow.kind}{" "}
              {resource.workflow.bindAddress}:{resource.workflow.bindPort || t("agentAccess.auto")}
              {resource.workflow.kind !== "D" && ` → ${resource.workflow.targetHost}:${resource.workflow.targetPort}`}
            </span>
            <span className="break-all" dir="ltr">{resource.workflow.route.map(endpointLabel).join(" → ")}</span>
            {resource.workflow.status && <CommandCard description={t("service.checkStatus", { ns: "commands" })} command={resource.workflow.status} />}
            {resource.workflow.health && <CommandCard description={t("service.checkHealth", { ns: "commands" })} command={resource.workflow.health} />}
          </div>
        )}
        {resource.paths?.map((path) => (
          <code key={path} className="break-all" dir="ltr">
            {path}
          </code>
        ))}
        {resource.path && (
          <>
            <code className="break-all" dir="ltr">
              {resource.path}
              {resource.renameTo && ` → ${resource.renameTo}`}
            </code>
            {cap === "filewrite" && resource.size !== undefined && (
              <small>
                {t("agentAccess.writeSize", { count: resource.size })}
              </small>
            )}
            {resource.root && (
              <details>
                <summary>{t("agentAccess.details")}</summary>
                <div className="grid gap-1">
                  <span>
                    {t(
                      cap === "filewrite"
                        ? "agentAccess.writeRoot"
                        : "agentAccess.readRoot",
                    )}{" "}
                    · {resource.root}
                  </span>
                  {resource.sha256 && (
                    <code className="break-all" dir="ltr">
                      SHA-256 · {resource.sha256}
                    </code>
                  )}
                </div>
              </details>
            )}
          </>
        )}
        {resource.kind && (
          <span>
            {resource.kind} · {resource.bindAddress}:
            {resource.bindPort || t("agentAccess.auto")}{" "}
            {resource.kind !== "D" &&
              `→ ${resource.targetHost}:${resource.targetPort}`}
          </span>
        )}
        {resource.action && actionLabel && (
          <span>
            {actionLabel}
          </span>
        )}
      </div>
    );
  }
  const { target, changes } = summary;
  const { host, service, forward } = changes;
  return (
    <div className="grid min-w-0 gap-1 break-words text-xs">
      {target && (
        <span className="text-muted-foreground">{endpointLabel(target)}</span>
      )}
      {host && (
        <span>
          {t("host")}
          {host.name && ` · ${host.name}`}
          <AppearancePreview value={host.appearance} />
          {[host.user, host.address, host.port].some(Boolean) &&
            " · " +
              [host.user, host.address, host.port].filter(Boolean).join(" · ")}
        </span>
      )}
      {service && (
        <span>
          {!compact && t("title", { ns: "commands" }) + " · "}
          {service.name ?? service.id}
          {service.port && ` · ${service.port}`}
          <AppearancePreview value={service.appearance} />
        </span>
      )}
      {summary.protocolChanges?.service && (
        <ProtocolChangeRow change={summary.protocolChanges.service} fallback="authAuto" />
      )}
      {service?.previous && service.control && (
        <div className="grid gap-1">
          {[
            { label: t("agentAccess.beforeTemplate"), definition: service.previous },
            { label: t("agentAccess.afterTemplate"), definition: { ...service.previous, name: service.name ?? service.previous.name, actions: service.commands ?? [], control: service.control } },
          ].map(({ label, definition }) => (
            <details key={label}>
              <summary>{label}</summary>
              <ServiceReview service={definition} endpoint={target?.name ?? ""} />
            </details>
          ))}
        </div>
      )}
      {!service?.previous && service?.commands?.map((action) => (
        <div key={action.id}>
          <strong>
            {serviceActionLabel(action, key => t(key, { ns: "commands" }))}
          </strong>
          <CommandCard command={action.command} />
          <details>
            <summary>{t("agentAccess.details")}</summary>
            <dl className="agent-fields">
              {Object.entries(action)
                .filter(
                  ([field]) => !["command", "id", "label"].includes(field),
                )
                .map(([k, v]) => (
                  <div key={k}>
                    <dt>{k}</dt>
                    <dd>
                      {typeof v === "object" ? JSON.stringify(v) : String(v)}
                    </dd>
                  </div>
                ))}
            </dl>
          </details>
        </div>
      ))}
      {service?.removeCommands?.length && (
        <span>
          {t("agentAccess.delete")} · {service.removeCommands.join(", ")}
        </span>
      )}
      {forward && (
        <span>
          {!compact && t("agentAccess.forwardResource") + " · "}
          {forward.kind ? (
            <>
              {forward.name !== service?.name && forward.name + " · "}
              {forward.kind} {forward.bindAddress}:
              {forward.bindPort || t("agentAccess.auto")}{" "}
              {forward.kind !== "D" &&
                `→ ${forward.targetHost}:${forward.targetPort}`}
            </>
          ) : (
            forward.id
          )}
          <AppearancePreview value={forward.appearance} />
        </span>
      )}
      {summary.protocolChanges?.forward && (
        <ProtocolChangeRow change={summary.protocolChanges.forward} fallback="serviceNoProtocol" />
      )}
      {summary.desktopReview && <DesktopReviewDetails review={summary.desktopReview} />}
      {changes.delete && (
        <span>
          {changes.delete.kind === "service"
            ? t("title", { ns: "commands" })
            : t(changes.delete.kind === "host" ? "host" : "agentAccess.forwardResource")}
          {" · "}{changes.delete.id}
        </span>
      )}
      {summary.affected && (
        <span>
          {[
            ...summary.affected.services.map(service => service.name),
            ...summary.affected.forwards.map(forward => forward.running
              ? `${forward.name} (${t("stop")} · ${forward.running.user})`
              : forward.name),
          ].join(" · ")}
        </span>
      )}
      {forward?.serviceIds && (
        <span>{t("associatedServices", { ns: "commands" })} · {forward.serviceIds.join(", ") || "∅"}</span>
      )}
      {forward?.serviceId && (
        <span>
          {t("title", { ns: "commands" })} · {forward.serviceId}
        </span>
      )}
    </div>
  );
}
type ProtocolChange<T extends DirectProtocol> = { from: T | null; to: T | null };

type EndpointReview = RuntimeScope["route"][number];
interface DesktopReview {
  route?: { before: EndpointReview[] | null; after: EndpointReview[] };
  login?: { before?: EndpointReview; after?: EndpointReview; useDefault: boolean };
  probes?: { control: ServiceControl; statusCommand?: string };
  ports?: { from: number | null; to: number; forwards: { name: string; kind: string; from: number; to: number }[] };
  forwardPolicy?: {
    autoConnect: boolean | null;
    reconnect?: { enabled: boolean; maxAttempts: number; initialDelaySecs: number; maxDelaySecs: number };
    command?: string;
    kind: string;
    bindAddress: string;
    bindPort: number;
    targetHost?: string;
    targetPort?: number;
  };
}

function DesktopReviewDetails({ review }: { review: DesktopReview }) {
  const { t } = useTranslation("tunnel");
  const { route, login, probes, ports, forwardPolicy } = review;
  const onOff = (enabled: boolean) => t(enabled ? "agentAccess.allow" : "commands:service.disabled");
  return (
    <div className="grid gap-1">
      <dl className="agent-fields">
        {route && (
          <div>
            <dt>{t("proxyJump")}</dt>
            <dd dir="ltr">
              {route.before && <div>{route.before.map(endpointLabel).join(" → ")} ↓</div>}
              {route.after.map(endpointLabel).join(" → ")}
            </dd>
          </div>
        )}
        {login && (
          <div>
            <dt>{t("defaultLogin")}</dt>
            <dd>{login.before && endpointLabel(login.before) + " → "}
              {login.useDefault ? t("authAuto") : login.after && endpointLabel(login.after)}
            </dd>
          </div>
        )}
        {ports && (
          <>
            <div><dt>{t("targetPort")}</dt><dd>{ports.from ?? t("serviceNoProtocol")} → {ports.to}</dd></div>
            {ports.forwards.map((forward) => (
              <div key={forward.kind + forward.name}>
                <dt>{forward.kind} · {forward.name}</dt><dd>{forward.from} → {forward.to}</dd>
              </div>
            ))}
          </>
        )}
        {forwardPolicy && (
          <>
            <div><dt>{t("agentAccess.forwardResource")}</dt><dd dir="ltr">
              {forwardPolicy.kind} {forwardPolicy.bindAddress}:{forwardPolicy.bindPort || t("agentAccess.auto")}
              {forwardPolicy.kind !== "D" && ` → ${forwardPolicy.targetHost}:${forwardPolicy.targetPort}`}
            </dd></div>
            {forwardPolicy.autoConnect !== null &&
              <div><dt>{t("autoConnect")}</dt><dd>{onOff(forwardPolicy.autoConnect)}</dd></div>}
            {forwardPolicy.reconnect && (
              <>
                <div><dt>{t("autoReconnect")}</dt><dd>{onOff(forwardPolicy.reconnect.enabled)}</dd></div>
                <div><dt>{t("retryCount")}</dt><dd>{forwardPolicy.reconnect.maxAttempts} · {forwardPolicy.reconnect.initialDelaySecs}–{forwardPolicy.reconnect.maxDelaySecs} s</dd></div>
              </>
            )}
          </>
        )}
        {probes && (
          <>
            <div><dt>{t("service.statusRules", { ns: "commands" })}</dt><dd>{probes.control.statusProbe?.mode ?? t("service.disabled", { ns: "commands" })}</dd></div>
            <div><dt>{t("service.checkAfter", { ns: "commands" })}</dt><dd>{onOff(probes.control.checkAfterActions)}</dd></div>
            <div><dt>{t("service.repeatable", { ns: "commands" })}</dt><dd>{onOff(probes.control.healthProbe?.repeatable ?? false)}</dd></div>
            <div><dt>{t("service.startAction", { ns: "commands" })}</dt><dd>{probes.control.startActionId ?? t("service.disabled", { ns: "commands" })}</dd></div>
          </>
        )}
      </dl>
      {probes?.statusCommand && <CommandCard description={t("service.checkStatus", { ns: "commands" })} command={probes.statusCommand} />}
      {probes?.control.healthProbe && <CommandCard description={t("service.healthCommand", { ns: "commands" })} command={probes.control.healthProbe.command} />}
      {forwardPolicy?.command && <CommandCard description={t("agentAccess.shellScope")} command={forwardPolicy.command} />}
    </div>
  );
}

function ProtocolChangeRow({ change, fallback }: {
  change: ProtocolChange<DirectProtocol>;
  fallback: "authAuto" | "serviceNoProtocol";
}) {
  const { t } = useTranslation("tunnel");
  const label = (protocol: DirectProtocol | null) => protocol ? directProtocols[protocol] : t(fallback);
  return (
    <dl className="agent-fields">
      <div>
        <dt>{t("serviceProtocol")}</dt>
        <dd>{label(change.from)} → {label(change.to)}</dd>
      </div>
    </dl>
  );
}

function AppearancePreview({ value }: { value?: Host["appearance"] }) {
  const { t } = useTranslation("tunnel");
  if (!value) return null;
  return (
    <span className="ms-1 inline-flex items-center gap-1 align-middle text-muted-foreground">
      <span aria-hidden="true">
        <ConnectionIcon icon={value.icon} color={value.color ?? null} />
      </span>
      {[value.icon?.value, value.color].filter(Boolean).join(" · ") ||
        t("agentAccess.auto")}
    </span>
  );
}
function isCanvasRequest(request: Pending) {
  const cap = request.summary?.runtime?.cap;
  return !request.summary?.inventory && (cap === "canvas" || cap === "localcanvas");
}
function Actions({ request }: { request: Pending }) {
  const { t } = useTranslation("tunnel");
  const [busy, setBusy] = useState(false);
  const decide = async (decision: string) => {
    setBusy(true);
    try {
      await change("agent_decide", { id: request.id, decision });
    } finally {
      setBusy(false);
    }
  };
  if (request.kind === "hosts") {
    return (
      <Button
        size="sm"
        onClick={() => openReview({ kind: "hosts", id: request.id })}
      >
        {t(request.serviceConsent ? "agentAccess.serviceConsentReview" : request.project ? "agentAccess.reviewProject" : "agentAccess.reviewHosts")}
      </Button>
    );
  }
  if (request.kind === "auth" && request.prompt) {
    const { nonce } = request.prompt;
    return (
      <div className="flex gap-1">
        <Button
          size="sm"
          onClick={() => {
            closeReview();
            useAccess.setState({ selected: nonce });
          }}
        >
          {t(request.prompt.fingerprint ? "trust" : "agentAccess.openAuth")}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          onClick={() =>
            void change("agent_respond", {
              id: request.id,
              nonce,
              secrets: {},
              remember: [],
              cancel: true,
            })
          }
        >
          {t("cancel")}
        </Button>
      </div>
    );
  }
  if (request.extension || request.overwrite)
    return (
      <div className="flex gap-1">
        {[true, false].map((allow) => (
          <Button
            key={String(allow)}
            size="sm"
            variant={
              allow && request.overwrite
                ? "destructive"
                : allow
                  ? "outline"
                  : "ghost"
            }
            onClick={() =>
              void taskControl({
                action: "resolve",
                id: request.taskId,
                request: request.id,
                allow,
              })
            }
          >
            {t(
              allow
                ? request.overwrite
                  ? "agentAccess.overwriteFile"
                  : "agentAccess.allowExtension"
                : "agentAccess.reject",
            )}
          </Button>
        ))}
      </div>
    );
  const commandApproval = isHighRiskCommand(request.summary?.runtime?.cap);
  if (request.risk === "danger" && !commandApproval) {
    const direct =
      request.taskId && request.paths?.length === 1 && !request.changed?.length;
    return (
      <div className="flex gap-1">
        <Button
          size="sm"
          variant="destructive"
          onClick={() =>
            direct
              ? void taskControl({
                  action: "resolve",
                  id: request.taskId,
                  request: request.id,
                  allow: true,
                })
              : openReview({ kind: "danger", id: request.id })
          }
        >
          {direct
            ? t("agentAccess.deleteCount", { count: 1 })
            : t("agentAccess.reviewDelete")}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() =>
            void (request.taskId
              ? taskControl({
                  action: "resolve",
                  id: request.taskId,
                  request: request.id,
                  allow: false,
                })
              : decide("deny"))
          }
        >
          {t("agentAccess.reject")}
        </Button>
      </div>
    );
  }
  const directory = request.summary?.runtime?.resource.workspace;
  const choices =
    request.kind === "pair"
      ? ["pair", "deny"]
      : commandApproval || request.canRemember === false
        ? ["once", "deny"]
        : ["once", "always", "deny"];
  return (
    <div className="flex flex-wrap gap-1">
      {choices.map((choice) => (
        <Button
          type="button"
          variant={
            choice === "once" && commandApproval
              ? "destructive"
              : choice === "pair" || choice === "once"
                ? "default"
                : choice === "deny"
                  ? "ghost"
                  : "outline"
          }
          size="sm"
          key={choice}
          title={choice === "always" && request.settingScopes?.length
            ? [t("agentAccess.generalPermissions"), ...request.settingScopes.map(cap => t("agentAccess." + cap))].join(" · ")
            : undefined}
          disabled={busy}
          className={choice === "always" && request.allHosts ? "text-destructive" : undefined}
          onClick={() => void decide(choice === "pair" ? "once" : choice === "always" && request.allHosts ? "alwaysAllHosts" : choice)}
        >
          {t(
            `agentAccess.${choice === "always" && request.allHosts ? "alwaysAllHosts" : choice === "always" && directory ? "addRoot" : choice === "always" && isCanvasRequest(request) ? "alwaysLayout" : choice === "deny" ? "reject" : choice === "pair" && !request.code ? "admit" : choice}`,
          )}
        </Button>
      ))}
    </div>
  );
}
function RequestBody({ request }: { request: Pending }) {
  const { t } = useTranslation("tunnel");
  const runtime = request.summary?.runtime;
  const endpoint = runtime?.route.at(-1);
  const targetName = runtime?.resource.localTarget ? t("local") : endpoint && endpointLabel(endpoint);
  const host = request.kind === "hosts" && request.candidates?.length === 1
    ? request.candidates[0]
    : undefined;
  const scopedRule = request.kind === "approval" && runtime?.decision && !runtime.resource.workspace && request.canRemember && targetName
    ? [
        targetName,
        runtime.cap === "runservice"
          ? [runtime.resource.name, agentServiceActionLabel(runtime.resource.action, runtime.resource.label)].filter(Boolean).join(" · ")
          : t("agentAccess." + runtime.cap),
        runtime.resource.root,
      ].filter(Boolean).join(" · ")
    : undefined;
  return (
    <div className="agent-request-body">
      {(request.taskName || request.summary?.taskName || request.project?.spec.name) && (
        <strong>{request.taskName || request.summary?.taskName || request.project?.spec.name}</strong>
      )}
      {request.target && (
        <span className="break-words text-xs">
          {endpointLabel(request.target)}
        </span>
      )}
      {host && (
        <span className="break-words text-xs">
          {host.user ? endpointLabel(host) : `${host.name} · ${host.address}:${host.port}`}
        </span>
      )}
      {request.kind === "hosts" && !request.project && request.operationCapability && (
        <span className="break-words text-xs text-muted-foreground">
          {request.serviceConsent
            ? [request.serviceConsent.name, request.serviceConsent.protocol?.toUpperCase()].filter(Boolean).join(" · ")
            : t("agentAccess." + request.operationCapability)}
        </span>
      )}
      {request.overwrite && (
        <div className="grid gap-1 break-all text-xs">
          <code dir="ltr">{request.overwrite.path}</code>
          <span>
            {t("agentAccess.writeSize", { count: request.overwrite.bytes })} ·{" "}
            <code>{request.overwrite.version}</code>
          </span>
        </div>
      )}
      {request.paths && (
        <span className="break-all text-xs">
          {t("agentAccess.deleteCount", { count: request.paths.length })} ·{" "}
          {request.paths[0]}
        </span>
      )}
      {request.extension && request.previous && (
        <Extension before={request.previous} after={request.extension} />
      )}
      {request.kind === "pair" && (
        <p className="text-xs">{t("agentAccess.admitScope")}</p>
      )}
      {request.kind === "pair" && request.code ? (
        <span>
          {t("agentAccess.pairCode")}{" "}
          <strong className="font-mono">{request.code}</strong>
        </span>
      ) : request.kind === "auth" && request.summary?.target ? (
        <div className="grid gap-1 text-xs">
          <span>{endpointLabel(request.summary.target)}</span>
          {runtime && (
            <span className="break-all text-muted-foreground">
              {t(runtimeAction(runtime))} {runtime.resource.path}
            </span>
          )}
        </div>
      ) : (
        request.summary && <ScopeSummary summary={request.summary} compact />
      )}
      {request.kind === "approval" && runtime?.decision && (
        <p className="text-xs text-muted-foreground">
          {t("agentAccess.policyReason." + runtime.decision.reason)} · {runtime.decision.rule === "local" ? t("local") : t("agentAccess.policySource." + runtime.decision.rule)}
        </p>
      )}
      {scopedRule && <p className="break-words text-xs text-muted-foreground">{t("agentAccess.rememberScope", { scope: scopedRule })}</p>}
      <div className="agent-request-actions">
        <Actions request={request} />
      </div>
    </div>
  );
}

function AgentAvatar({ owner }: { owner?: string }) {
  const svg = useAccess(
    (s) => s.data?.agents.find((a) => a.id === owner)?.icon,
  );
  const src = useMemo(() => {
    if (!svg) return undefined;
    try {
      return (
        "data:image/svg+xml;charset=utf-8," +
        encodeURIComponent(sanitizeStaticSvg(svg, 32 * 1024))
      );
    } catch {
      return undefined;
    }
  }, [svg]);
  return src ? (
    <img
      alt=""
      src={src}
      className="inline-block size-5 shrink-0 rounded object-contain align-middle"
    />
  ) : (
    <BotMessageSquareIcon aria-hidden="true" className="size-4 shrink-0" />
  );
}
function RequestHeading({ request, resourceIcon }: { request: Pending; resourceIcon?: React.ReactNode }) {
  const { t } = useTranslation("tunnel");
  const action = t(requestAction(request));
  return (
    <span
      className="agent-request-heading"
      data-risk={request.risk}
      title={`${request.name} · ${action}`}
    >
      <span className="agent-action-title">
        <RiskMark risk={request.risk} auth={request.kind === "auth"} iconOnly />
        {resourceIcon}
        <strong>{action}</strong>
      </span>
      <span className="agent-request-actor">
        <AgentAvatar owner={request.owner} />
        <span>{request.name}</span>
      </span>
    </span>
  );
}
function AgentAuthentication({ request }: { request: Pending }) {
  const { t } = useTranslation("tunnel");
  const [values, setValues] = useState<Record<string, string>>({});
  const [remember, setRemember] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  const formId = useId();
  const cancelButton = useRef<HTMLButtonElement>(null);
  const prompt = request.prompt!;
  const submit = async () => {
    setBusy(true);
    await change("agent_respond", {
      id: request.id,
      nonce: prompt.nonce,
      secrets: values,
      remember: Object.keys(remember).filter((id) => remember[id]),
      cancel: false,
    });
    setBusy(false);
  };
  return (
    <Modal
      initialFocus={prompt.fingerprint ? cancelButton : undefined}
      title={t(prompt.fingerprint ? "trust" : "auth")}
      description={t("agentAccess.authRequest", { name: request.name })}
      close={() => useAccess.setState({ selected: undefined })}
    >
      {prompt.fingerprint ? (
        <>
          <p>{t("trustHelp")}</p>
          <strong>{prompt.endpoint}</strong>
          <code className="fingerprint">{prompt.fingerprint}</code>
        </>
      ) : (
        <form
          id={formId}
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          {prompt.hosts?.map((h) => (
            <AuthenticationField
              key={h.id}
              host={h}
              value={values[h.id] || ""}
              onChange={(v) => setValues((old) => ({ ...old, [h.id]: v }))}
              remember={!!remember[h.id]}
              onRemember={(v) => setRemember((old) => ({ ...old, [h.id]: v }))}
            />
          ))}
        </form>
      )}
      <ModalActions>
        <Button
          ref={cancelButton}
          variant="ghost"
          disabled={busy}
          onClick={() =>
            void change("agent_respond", {
              id: request.id,
              nonce: prompt.nonce,
              secrets: {},
              remember: [],
              cancel: true,
            })
          }
        >
          {t("trustReject")}
        </Button>
        {prompt.fingerprint ? (
          <Button disabled={busy} onClick={() => void submit()}>
            {t("trustAccept")}
          </Button>
        ) : (
          <Button disabled={busy} type="submit" form={formId}>
            {t("connect")}
          </Button>
        )}
      </ModalActions>
    </Modal>
  );
}
function toastId(request: Pending) {
  return request.prompt?.nonce ?? `${request.id}-${request.kind}`;
}
export function AgentNotifications({ workspace }: { workspace: Snapshot }) {
  const data = useAccess((s) => s.data);
  useAgentThemeQueue(data?.themeQueue);
  const selected = useAccess((s) => s.selected);
  const dialog = useTaskDialog((s) => s.dialog);
  const shown = useRef(new Set<string>());
  const { t } = useTranslation("tunnel");
  useEffect(() => {
    if (!desktop) return;
    let active = true;
    const listening = listen("agent://changed", () => {
      if (active) void refresh();
    });
    const configListening = listen<ConfigActivity>("agent://config-activity", ({payload}) => {
      if (active) receiveActivity(payload);
    }, {target: "main"});
    const logListening = listen<ProjectLogUpdate>("agent://project-log", ({ payload }) => {
      if (!active) return;
      const tasks = useAccess.getState().data?.tasks;
      if (!tasks?.some((task) => task.id === payload.taskId) || !receiveProjectLogs([payload])) {
        void refresh();
      }
    }, { target: "main" });
    const skillListening = listen("agent-skill-changed", () => {
      if (active) void refreshAgentSkill();
    }, { target: "main" });
    void skillListening.catch(() => {});
    void Promise.all([listening, configListening, logListening])
      .then(() => {
        if (active) void refresh();
      })
      .catch((e) => {
        if (active) useAccess.setState({ error: String(e) });
      });
    return () => {
      active = false;
      void listening.then((stop) => stop()).catch(() => {});
      void configListening.then((stop) => stop()).catch(() => {});
      void logListening.then((stop) => stop()).catch(() => {});
      void skillListening.then((stop) => stop()).catch(() => {});
    };
  }, []);
  useEffect(() => {
    const pending = new Set(data?.pending.map(toastId));
    for (const id of shown.current)
      if (!pending.has(id)) {
        toast.close(id);
        shown.current.delete(id);
      }
    const requests = data?.pending ?? [];
    const layoutOwners = new Set(
      requests
        .filter((r) => isCanvasRequest(r) && shown.current.has(toastId(r)))
        .map((r) => r.owner),
    );
    for (const request of requests) {
      const id = toastId(request);
      if (isCanvasRequest(request)) {
        if (layoutOwners.has(request.owner)) continue;
        layoutOwners.add(request.owner);
      }
      if (shown.current.has(id)) continue;
      shown.current.add(id);
      toast.add({
        id,
        type:
          request.risk === "danger"
            ? "error"
            : request.risk === "attention"
              ? "warning"
              : "info",
        timeout: 0,
        title: <RequestHeading request={request} resourceIcon={request.summary?.runtime?.resource.localTarget
          ? <MonitorIcon aria-hidden="true" />
          : activityResourceIcon(workspace, request.activityTarget)} />,
        data: { icon: false, actions: <RequestBody request={request} /> },
      });
    }
  }, [data, t, workspace]);
  const request = data?.pending.find(
    (r) => r.kind === "auth" && r.prompt?.nonce === selected,
  );
  if (dialog?.kind === "hosts") {
    const pending = data?.pending.find(
      (item) => item.id === dialog.id && item.kind === "hosts",
    );
    if (pending) return <HostListReview key={pending.id} request={pending} />;
  }
  if (dialog?.kind === "danger") {
    const p = data?.pending.find((p) => p.id === dialog.id);
    if (p && !isHighRiskCommand(p.summary?.runtime?.cap)) {
      const summary = p.summary;
      const deletionKind = summary?.changes.delete?.kind;
      const related = deletionKind === "forward" ? summary?.affected?.services : summary?.affected?.unlinkedServices;
      const paths =
        p.paths ?? summary?.runtime?.resource.paths ??
        [
          summary?.changes.delete?.kind === "host" && summary.target
            ? summary.target.name + " · " + summary.changes.delete.id
            : undefined,
          ...(summary?.changes.service?.removeCommands ?? []),
          ...(deletionKind === "forward" ? [] : summary?.affected?.services ?? []).map(
            (s) => t("title", { ns: "commands" }) + " · " + s.name + " · " + s.id,
          ),
          ...(summary?.affected?.forwards ?? []).map(
            (f) => [
              deletionKind === "service" ? t("deletedLocalForwards", {ns:"commands"}) : t("agentAccess.forwardResource"),
              f.name,
              f.bindAddress && f.bindAddress + ":" + (f.bindPort || t("autoPort")),
              f.id,
            ].filter(Boolean).join(" · "),
          ),
        ].filter((x): x is string => !!x);
      const target = p.target ?? summary?.target;
      return (
        <DangerDialog
          key={p.id}
          changed={p.changed}
          related={related?.map(s => s.name + " · " + s.id)}
          title={t(requestAction(p))}
          label={[p.name, p.taskName, summary?.runtime?.resource.localTarget ? t("local") : target && endpointLabel(target)]
            .filter(Boolean)
            .join(" · ")}
          paths={[...new Set(paths)]}
          decide={async (allow) => {
            if (p.taskId) {
              if (
                await taskControl({
                  action: "resolve",
                  id: p.taskId,
                  request: p.id,
                  allow,
                })
              )
                closeReview();
            } else {
              await change("agent_decide", {
                id: p.id,
                decision: allow ? "once" : "deny",
              });
              closeReview();
            }
          }}
        />
      );
    }
  }
  return request ? (
    <AgentAuthentication key={selected} request={request} />
  ) : null;
}
function HostListReview({ request }: { request: Pending }) {
  const { t } = useTranslation("tunnel");
  const [checked, setChecked] = useState<string[]>(() =>
    request.fixedHosts
      ? (request.candidates ?? []).map((h) => h.id)
      : [],
  );
  const [accounts, setAccounts] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const cancel = useRef<HTMLButtonElement>(null);
  const candidates = request.candidates ?? [];
  const project = request.project;
  const service = request.serviceConsent;
  const specific = !!(project || service);
  const serviceHost = service && candidates[0];
  const serviceLogin = serviceHost && (accounts[serviceHost.id] ?? serviceHost.selectedLogin);
  const serviceChoice = serviceHost?.accountChoices?.find(choice => choice.id === serviceLogin);
  const canApprove = !service || !!serviceChoice;
  const client = service?.protocol === "vnc" ? "OriaSSH VNC" : t("systemDefault");
  const rememberAllHosts = !project && request.allHosts;
  const selected = candidates
    .filter((host) => checked.includes(host.id))
    .map((host) => host.id);
  const submit = async (decision: string) => {
    setBusy(true);
    try {
      const hosts = decision === "alwaysAllHosts" ? candidates.map(host => host.id) : selected;
      const selectedAccounts = Object.fromEntries(hosts
        .filter(host => accounts[host])
        .map(host => [host, accounts[host]]));
      if (await change("agent_decide", {
        id: request.id,
        decision,
        selected: hosts,
        ...(decision !== "deny" && Object.keys(selectedAccounts).length ? { selectedAccounts } : {}),
      })) closeReview();
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={t(requestAction(request))}
      description={[
        request.name,
        request.alias,
        request.forwardName,
        !specific && request.operationCapability && t("agentAccess." + request.operationCapability),
      ]
        .filter(Boolean)
        .join(" · ")}
      close={closeReview}
      initialFocus={cancel}
    >
      {service && (
        <p className="break-words text-sm">
          {service.startForward
            ? t("agentAccess.serviceConsentStart", {name: service.name, forward: service.forwardName, client,
                bind: [service.bindAddress, service.bindPort || t("autoPort")].join(":"),
                target: [service.targetHost, service.targetPort].join(":")})
            : t("agentAccess.serviceConsentOpen", {name: service.name, client, url: service.serviceUrl})}
        </p>
      )}
      {project && <ProjectReviewScope spec={project.spec} directory />}
      <fieldset className="grid min-w-0 gap-2">
        <legend className={specific ? "sr-only" : "mb-2 text-sm text-muted-foreground"}>
          {t(specific ? "agentAccess.accountAccess" : request.adding ? "agentAccess.selectDiscoveredHosts" : "agentAccess.selectHosts")}
        </legend>
        <div className={specific ? "grid min-w-0 gap-2" : "grid max-h-64 gap-2 overflow-auto overscroll-contain rounded-md border border-border p-2"}>
          {candidates.map(host => {
            const choices = host.accountChoices ?? [];
            const loginId = accounts[host.id] ?? host.selectedLogin;
            const login = choices.find(choice => choice.id === loginId);
            const endpoint = login ? { ...host, user: login.user } : host;
            const options = choices.map(choice => {
              const label = [choice.label, choice.user].filter(Boolean).join(" · ");
              const duplicate = choices.some(other => other.id !== choice.id && other.label === choice.label && other.user === choice.user);
              return { value: choice.id, label: duplicate ? label + " · " + choice.id : label };
            });
            const destination = (
              <span className="min-w-0 break-words">
                {endpoint.user ? endpointLabel(endpoint) : `${host.name} · ${host.address}:${host.port}`}
                {!!host.jumps?.length && (
                  <span className="mt-1 block text-muted-foreground">
                    {t("agentAccess.hostVia", { route: host.jumps.map(endpointLabel).join(" → ") })}
                  </span>
                )}
              </span>
            );
            return (
              <div key={host.id} className="grid min-w-0 gap-1">
                {specific && request.fixedHosts ? (
                  <div className="flex min-w-0 items-start gap-2 text-sm">
                    <ServerIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                    {destination}
                  </div>
                ) : (
                  <Label className="flex items-center gap-2 py-1">
                    <Checkbox
                      disabled={busy || !!request.fixedHosts}
                      checked={checked.includes(host.id)}
                      onCheckedChange={(yes) =>
                        setChecked((before) => yes ? [...before, host.id] : before.filter((id) => id !== host.id))
                      }
                    />
                    {destination}
                  </Label>
                )}
                {options.length > 1 && (
                  <div className="ms-6 min-w-0">
                    <Select
                      value={loginId}
                      items={options}
                      disabled={busy || !checked.includes(host.id)}
                      onValueChange={value => {
                        if (value) setAccounts(previous => ({ ...previous, [host.id]: value }));
                      }}
                    >
                      <SelectTrigger className="w-full" aria-label={[host.name, t("agentAccess.accountAccess")].join(" · ")}>
                        <SelectValue placeholder={t("agentAccess.accountAccess")} />
                      </SelectTrigger>
                      <SelectContent>
                        {options.map(item => <SelectItem key={item.value} value={item.value}>{item.label}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>
                )}
              </div>
            );
          })}
          {!candidates.length && <small>{t("agentAccess.noSshHosts")}</small>}
        </div>
        {!request.project && !request.adding && request.routineOnce && candidates.length > 0 && (
          <small className="text-muted-foreground">
            {t("agentAccess.hostRoutineOnce")}
          </small>
        )}
      </fieldset>
      {project && request.canRemember !== false && (
        <p className="text-xs text-muted-foreground">{t("agentAccess.projectAccessNotice")}</p>
      )}
      {service && request.canRemember && (
        <p className="text-xs text-muted-foreground">{t("agentAccess.serviceConsentScope")}</p>
      )}
      <ModalActions className="flex-wrap">
        {!specific && (
          <Button ref={cancel} variant="ghost" disabled={busy} onClick={closeReview}>{t("cancel")}</Button>
        )}
        <Button ref={specific ? cancel : undefined} variant="ghost" disabled={busy} onClick={() => void submit("deny")}>
          {t("agentAccess.reject")}
        </Button>
        {specific && (
          <Button variant={service || request.canRemember === false ? "default" : "outline"} disabled={busy || !selected.length || !canApprove}
            onClick={() => void submit("once")}>
            {t("agentAccess.once")}
          </Button>
        )}
        {!request.adding && request.canRemember !== false && (!service || !serviceChoice || serviceChoice.canRemember) && (
          <Button
            variant={project ? "default" : "outline"}
            className={rememberAllHosts ? "text-destructive" : undefined}
            disabled={busy || !canApprove || !(rememberAllHosts ? candidates.length : selected.length)}
            onClick={() => void submit(rememberAllHosts ? "alwaysAllHosts" : "always")}
          >
            {t(project ? "agentAccess.addRoot" : service ? "agentAccess.serviceConsentRemember" : rememberAllHosts ? "agentAccess.alwaysAllHosts" : "agentAccess.always")}
          </Button>
        )}
        {!specific && (
          <Button disabled={busy || !selected.length || !canApprove} onClick={() => void submit("once")}>
            {t(request.adding ? "agentAccess.addDiscoveredHosts" : "agentAccess.once")}
          </Button>
        )}
      </ModalActions>
    </Modal>
  );
}

function Toggle({
  name,
  description,
  value,
  disabled,
  update,
}: {
  name: string;
  description?: string;
  value: boolean;
  disabled?: boolean;
  update: (value: boolean) => void;
}) {
  const id = useId();
  const saving = useAccess((s) => s.saving);
  return (
    <Item className="rounded-none border-0">
      <ItemContent>
        <ItemTitle className="gap-1.5">
          <Label htmlFor={id}>{name}</Label>
          {description && <PermissionDescription name={name} description={description} descriptionId={id + "-hint"} />}
        </ItemTitle>
      </ItemContent>
      <ItemActions>
        <Switch
          id={id}
          aria-label={name}
          aria-describedby={description ? id + "-hint" : undefined}
          disabled={saving || disabled}
          checked={value}
          onCheckedChange={update}
        />
      </ItemActions>
    </Item>
  );
}
function PermissionDescription({ name, description, descriptionId }: {
  name: string;
  description: string;
  descriptionId?: string;
}) {
  const { t } = useTranslation("tunnel");
  const id = useId();
  const [open, setOpen] = useState(false);
  const hint = descriptionId ?? id + "-description";
  return (
    <Popover open={open} onOpenChange={setOpen} triggerId={id}>
      <PopoverTrigger id={id} openOnHover delay={180} closeDelay={160}
        aria-label={t("agentAccess.aboutPermission", { name })}
        aria-describedby={hint}
        onFocus={event => {
          if (event.currentTarget.matches(":focus-visible")) setOpen(true);
        }}
        render={<Button variant="ghost" size="icon-xs" />}>
        <InfoIcon aria-hidden="true" />
      </PopoverTrigger>
      <span id={hint} hidden>{description}</span>
      <PopoverContent align="start" initialFocus={false} className="max-w-[calc(100vw-2rem)]">
        <PopoverTitle>{name}</PopoverTitle>
        <p className="wrap-break-word">{description}</p>
      </PopoverContent>
    </Popover>
  );
}

function ModeField({
  inherited,
  inheritFrom,
  reset,
  source,
  danger = false,
  description,
  askLabel,
  name,
  value,
  selectedMode,
  disabled,
  update,
}: {
  name: string;
  value: Mode;
  selectedMode?: Mode;
  disabled?: boolean;
  inherited?: boolean;
  inheritFrom?: string;
  reset?: () => void;
  source?: string;
  danger?: boolean;
  description?: string;
  askLabel?: string;
  update: (m: Mode) => void;
}) {
  const { t } = useTranslation("tunnel");
  const id = useId();
  const saving = useAccess((s) => s.saving);
  const choices: ("inherit" | Mode)[] = reset ? ["inherit", "deny", "ask", "allow"] : ["deny", "ask", "allow"];
  const modeLabel = (mode: Mode) => mode === "ask" && askLabel ? askLabel : t("agentAccess." + mode);
  const label = (mode: Mode | "inherit") => {
    if (mode !== "inherit") return modeLabel(mode);
    const origin = inheritFrom ?? t("agentAccess.inherit");
    return inherited ? [origin, modeLabel(value)].join(" · ") : origin;
  };
  const items = choices.map(value => ({ value, label: label(value) }));
  const constrained = !disabled && selectedMode && value !== selectedMode;
  return (
    <Item className="rounded-none border-0">
      <ItemContent>
        <ItemTitle className="gap-1.5">
          <Label htmlFor={id}>{name}</Label>
          {description && <PermissionDescription name={name} description={description} descriptionId={id + "-hint"} />}
        </ItemTitle>
        {(source || constrained) && <small id={id + "-source"} className="text-muted-foreground">
          {[source, constrained && t("agentAccess.effectiveMode", { mode: label(value) })].filter(Boolean).join(" · ")}
        </small>}
      </ItemContent>
      <ItemActions>
        <Select
          items={items}
          value={disabled ? "deny" : inherited && reset ? "inherit" : selectedMode ?? value}
          disabled={saving || disabled}
          onValueChange={(m) => {
            if (m === "inherit") reset?.();
            else if (m === "deny" || m === "ask" || m === "allow") update(m);
          }}
        >
          <SelectTrigger id={id} aria-label={name} aria-describedby={[description && id + "-hint", (source || constrained) && id + "-source"].filter(Boolean).join(" ") || undefined} className={danger && (selectedMode ?? value) === "allow" && !disabled ? "text-destructive" : undefined}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent fitOptions>
            {items.map((m) => (
              <SelectItem
                key={m.value}
                className={danger && m.value === "allow" ? "text-destructive focus:text-destructive" : undefined}
                value={m.value}
              >
                {m.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </ItemActions>
    </Item>
  );
}
function HostVisibility({ agent, host }: { agent: Agent; host: Host }) {
  const { t } = useTranslation("tunnel");
  const visibility = agent.visibility[host.id];
  const mode = visibility?.mode ?? "ask";
  return (
    <ModeField
      name={t("agentAccess.useSshHost")}
      value={mode}
      inherited={!visibility?.explicit}
      inheritFrom={t("agentAccess.permissionOrigin.hostAccess")}
      source={visibility?.explicit ? t("agentAccess.permissionOrigin.custom") : undefined}
      reset={() => void edit("hostVisibility", { agent: agent.id, ids: [host.id], mode: null })}
      update={(mode) =>
        void edit("hostVisibility", { agent: agent.id, ids: [host.id], mode })
      }
    />
  );
}

function HostOperations({ agent, host }: { agent: Agent; host: Host }) {
  const { t } = useTranslation("tunnel");
  const title = t("agentAccess.hostPermissionSection");
  const hint = t(agent.unifiedSsh ? "agentAccess.uniformOperationHint" : "agentAccess.hostOperationHint");
  return (
    <SettingsSection title={title} titleAccessory={<PermissionDescription name={title} description={hint} />}>
      <ItemGroup className={panelClassName}>
        <HostVisibility agent={agent} host={host} />
      </ItemGroup>
      {!agent.unifiedSsh && (
        <>
          <PolicyPreset agent={agent} scope="host" host={host} />
          <PermissionGroups agent={agent} host={host} />
        </>
      )}
    </SettingsSection>
  );
}

function HostAccess({ agent, host, hosts, runs }: { agent: Agent; host: Host; hosts: Host[]; runs: ProjectTask[] }) {
  const { t } = useTranslation("tunnel");
  return (
    <Tabs defaultValue="host" className="min-w-0 gap-4">
      <TabsList variant="soft" className="max-w-full justify-start overflow-x-auto" aria-label={host.name}>
        <TabsTrigger value="host">{t("agentAccess.hostPermissionSection")}</TabsTrigger>
        <TabsTrigger value="account">{t("agentAccess.accountPermissionSection")}</TabsTrigger>
        <TabsTrigger value="directories">{t("agentAccess.directoryAccess")}</TabsTrigger>
      </TabsList>
      <TabsContent value="host"><HostOperations agent={agent} host={host} /></TabsContent>
      <TabsContent value="account"><AccountPolicies agent={agent} host={host} /></TabsContent>
      <TabsContent value="directories"><HostDirectories agent={agent} host={host} hosts={hosts} runs={runs} /></TabsContent>
    </Tabs>
  );
}

function AccountPolicies({ agent, host }: { agent: Agent; host: Host }) {
  const { t } = useTranslation("tunnel");
  const saving = useAccess(s => s.saving);
  const revision = useAccess(s => s.data?.revision);
  const policy = agent.accountPolicies[host.id];
  const [selected, setSelected] = useState("");
  const [review, setReview] = useState<{ account: AccountPolicy; mode: Mode; preview: string; revision: number }>();
  const cancel = useRef<HTMLButtonElement>(null);
  const account = policy?.accounts.find(item => item.id === selected)
    ?? policy?.accounts.find(item => item.id === policy.defaultLogin)
    ?? policy?.accounts[0];
  const choices = (policy?.accounts ?? []).map(item => ({
    value: item.id, label: item.label && item.label !== item.user ? item.user + " (" + item.label + ")" : item.user,
  }));
  const labels = new Map<string, number>();
  for (const choice of choices) labels.set(choice.label, (labels.get(choice.label) ?? 0) + 1);
  for (const choice of choices) if (labels.get(choice.label)! > 1) choice.label += " · " + choice.value;
  const hostBlocked = agent.visibility[host.id]?.mode === "deny";
  const title = t("agentAccess.accountPermissionSection");
  const hint = t(agent.unifiedSsh ? "agentAccess.uniformOperationHint" : "agentAccess.accountOverrideHint");
  return (
    <SettingsSection title={title} titleAccessory={<PermissionDescription name={title} description={hint} />}>
      {!account ? <p className="text-sm text-muted-foreground">{t("agentAccess.noAccounts")}</p> : (
        <>
          <div className="grid gap-3">
            {choices.length === 1 ? <p className="break-all text-sm font-medium">{choices[0].label}</p> : <Select
              value={account.id} onValueChange={id => { if (id) setSelected(id); }} items={choices}>
              <SelectTrigger aria-label={t("agentAccess.accountAccess")} className="w-full"><SelectValue /></SelectTrigger>
              <SelectContent fitOptions>{choices.map(choice => (
                <SelectItem key={choice.value} value={choice.value}>{choice.label}
                  {policy.defaultLogin === choice.value && <Badge variant="secondary">{t("agentAccess.agentDefault")}</Badge>}
                </SelectItem>
              ))}</SelectContent>
            </Select>}
            <ItemGroup className={panelClassName}>
              <ModeField
                name={t("agentAccess.useAccount")}
                value={account.mode}
                disabled={hostBlocked}
                update={mode => {
                  const revision = useAccess.getState().data?.revision;
                  if (revision == null) return;
                  if (mode === "allow") setReview({ account, mode, preview: agent.permissionPreview, revision });
                  else void edit("accountPolicy", { agent: agent.id, host: host.id, login: account.id, mode, preview: agent.permissionPreview }, revision);
                }}
              />
              {account.serviceAccess && <Item>
                <ItemContent><ItemTitle>{t("agentAccess.simpleServices")}</ItemTitle></ItemContent>
                <ItemActions><Button variant="outline" size="sm" disabled={saving || revision == null}
                  onClick={() => void edit("revokeServiceAccess", { agent: agent.id, host: host.id, login: account.id }, revision)}>
                  {t("agentAccess.revoke")}
                </Button></ItemActions>
              </Item>}
              <AccountDelegation key={account.id} agent={agent} host={host} account={account}
                revision={revision} saving={saving} edit={edit} />
              <Toggle
                name={t("agentAccess.transitAccount")}
                description={t("agentAccess.transitAccountHint")}
                value={account.transit}
                disabled={hostBlocked || account.mode !== "allow"}
                update={transit => void edit("accountPolicy", {
                  agent: agent.id, host: host.id, login: account.id, mode: account.mode, transit, preview: agent.permissionPreview,
                })}
              />
              <Item>
                <ItemContent>
                  <ItemTitle className="gap-1.5">
                    {t("agentAccess.agentDefault")}
                    <PermissionDescription name={t("agentAccess.agentDefault")} description={t("agentAccess.agentDefaultHint")} />
                  </ItemTitle>
                </ItemContent>
                <ItemActions>
                  {policy.defaultLogin === account.id
                    ? <Badge variant="secondary">{account.user}</Badge>
                    : <Button
                        variant="outline"
                        size="sm"
                        disabled={saving || hostBlocked || account.mode === "deny" || account.transit}
                        onClick={() => void edit("accountPolicy", {
                          agent: agent.id, host: host.id, login: account.id, mode: account.mode, makeDefault: true, preview: agent.permissionPreview,
                        })}
                      >{t("agentAccess.makeDefault")}</Button>}
                </ItemActions>
              </Item>
            </ItemGroup>
          </div>
          {!agent.unifiedSsh && account.mode !== "deny" && !account.transit && !hostBlocked && (
            <div className="grid gap-3">
              <PermissionGroups agent={agent} host={host} account={account} />
              <FixedCommandRules key={account.id} agent={agent} scope={{ host, account }} />
              {policy.services.length > 0 && <ServiceActionRules agent={agent} host={host} account={account} services={policy.services} />}
            </div>
          )}
        </>
      )}
      {review && (
        <Modal
          title={t("agentAccess.allowAccountTitle", { user: review.account.user })}
          description={t("agentAccess.allowAccountHint", { agent: agent.name, host: host.name })}
          initialFocus={cancel}
          close={() => setReview(undefined)}
        >
          <ModalActions>
            <Button ref={cancel} variant="ghost" onClick={() => setReview(undefined)}>{t("cancel")}</Button>
            <Button variant="destructive" disabled={saving} onClick={async () => {
              if (await edit("accountPolicy", {
                agent: agent.id, host: host.id, login: review.account.id, mode: review.mode, preview: review.preview,
              }, review.revision)) setReview(undefined);
            }}>{t("agentAccess.allow")}</Button>
          </ModalActions>
        </Modal>
      )}
    </SettingsSection>
  );
}

function FixedCommandRules({ agent, scope }: { agent: Agent; scope?: { host: Host; account: AccountPolicy } }) {
  const { t } = useTranslation("tunnel");
  const saving = useAccess(s => s.saving);
  const [draft, setDraft] = useState<{ program: string; arguments: string; revision: number; preview: string }>();
  const input = useRef<HTMLInputElement>(null);
  const argv = draft ? [
    draft.program.trim(),
    ...(draft.arguments ? draft.arguments.split("\n").filter((_, index, list) => index !== list.length - 1 || list[index] !== "") : []),
  ] : [];
  const program = argv[0] ?? "";
  const validProgram = program.startsWith("/") || !scope && /^(?:[a-z]:[\\/]|\\\\[^\\])/i.test(program);
  const commands = scope?.account.fixedCommands ?? agent.localFixedCommands;
  const submit = (argv: string[], add: boolean, preview = agent.permissionPreview, revision?: number) =>
    scope
      ? edit("fixedCommand", { agent: agent.id, host: scope.host.id, login: scope.account.id, argv, add, preview }, revision)
      : edit("localFixedCommand", { agent: agent.id, argv, add, preview }, revision);
  return (
    <ItemGroup className={panelClassName}>
      <Item>
        <ItemContent>
          <ItemTitle className="gap-1.5">
            {t("agentAccess.fixedCommands")}
            <PermissionDescription name={t("agentAccess.fixedCommands")} description={t("agentAccess.fixedCommandsHint")} />
          </ItemTitle>
        </ItemContent>
        <ItemActions>
          <Button variant="outline" size="sm" disabled={saving} onClick={() => {
            const revision = useAccess.getState().data?.revision;
            if (revision != null) setDraft({ program: "", arguments: "", revision, preview: agent.permissionPreview });
          }}><PlusIcon />{t("agentAccess.addFixedCommand")}</Button>
        </ItemActions>
      </Item>
      {commands.map(({ argv }) => {
        const label = displayCommand(argv);
        return (
          <Item key={JSON.stringify(argv)}>
            <ItemContent><code dir="ltr" className="break-all text-xs">{label}</code></ItemContent>
            <ItemActions><Button
              variant="ghost" size="icon-sm" disabled={saving}
              aria-label={t("agentAccess.revoke") + " · " + label}
              onClick={() => void submit(argv, false)}
            ><XIcon /></Button></ItemActions>
          </Item>
        );
      })}
      {draft && (
        <Modal
          title={t("agentAccess.addFixedCommand")}
          description={[agent.name, ...(scope ? [scope.host.name, scope.account.user] : [t("local")])].join(" · ")}
          initialFocus={input}
          close={() => setDraft(undefined)}
        >
          <form className="grid gap-3" onSubmit={async event => {
            event.preventDefault();
            if (validProgram && await submit(argv, true, draft.preview, draft.revision)) setDraft(undefined);
          }}>
            <Label className="grid gap-2">
              {t("agentAccess.commandProgram")}
              <Input ref={input} dir="ltr" value={draft.program} onChange={event => setDraft({ ...draft, program: event.target.value })} />
            </Label>
            <Label className="grid gap-2">
              {t("agentAccess.commandArguments")}
              <Textarea dir="ltr" value={draft.arguments} onChange={event => setDraft({ ...draft, arguments: event.target.value })} />
            </Label>
            {argv[0] && <CommandCard command={displayCommand(argv)} />}
            <ModalActions>
              <Button type="button" variant="ghost" onClick={() => setDraft(undefined)}>{t("cancel")}</Button>
              <Button type="submit" disabled={saving || !validProgram}>{t("save")}</Button>
            </ModalActions>
          </form>
        </Modal>
      )}
    </ItemGroup>
  );
}

function ServiceActionRules({ agent, host, account, services }: {
  agent: Agent;
  host: Host;
  account: AccountPolicy;
  services: HostAccountPolicy["services"];
}) {
  const { t } = useTranslation("tunnel");
  return (
    <details className={panelClassName}>
      <summary className="cursor-pointer p-3 text-sm font-medium">{t("agentAccess.serviceActionRules")}</summary>
      {services.map(service => (
        <div key={service.id}>
          <h4 className="px-3 py-1 text-xs font-semibold">{service.name}</h4>
          {service.actions.map(action => {
            const explicit = account.serviceActions[service.id]?.[action.id];
            const mode = account.effectiveServiceActions?.[service.id]?.[action.id]
              ?? explicit ?? account.effectiveModes.runservice ?? "deny";
            const policySource = account.sources.runservice ?? "default";
            const submit = (mode: Mode | null) => void edit("serviceAction", {
              agent: agent.id, host: host.id, login: account.id, service: service.id, action: action.id, mode, preview: agent.permissionPreview,
            });
            return <ModeField
              key={action.id}
              name={action.id === "$status" ? t("service.checkStatus", { ns: "commands" })
                : action.id === "$health" ? t("service.checkHealth", { ns: "commands" }) : action.label}
              value={mode}
              inherited={!explicit}
              inheritFrom={t("agentAccess.permissionOrigin." + policySource)}
              source={explicit === "allow" && mode === "ask"
                ? t("agentAccess.refreshServiceApproval")
                : explicit ? t("agentAccess.permissionOrigin.custom") : undefined}
              reset={() => submit(null)}
              update={submit}
            />;
          })}
        </div>
      ))}
    </details>
  );
}

export type AgentCanvasAction =
  | { action: "get"; host: string }
  | { action: "move"; host: string; x: number; y: number }
  | { action: "getlocal" }
  | { action: "movelocal"; x: number; y: number }
  | { action: "getport"; host: string; rule: string; end: "local" | "host" }
  | {
      action: "setport";
      host: string;
      rule: string;
      end: "local" | "host";
      placement: import("../tunnels/port-placement").PortPlacement | null;
    };
export function useAgentCanvas(
  ready: boolean,
  apply: (action: AgentCanvasAction) => unknown,
) {
  const queue = useAccess((s) => s.data?.canvasQueue);
  useEffect(() => {
    if (!ready) return;
    async function process(id: string) {
      const action = await invoke<AgentCanvasAction>("agent_canvas_claim", {
        id,
      });
      let result: unknown = null;
      let error: string | null = null;
      try {
        result = apply(action);
      } catch (e) {
        error = e instanceof Error ? e.message : "canvas_failed";
      }
      await invoke("agent_desktop_finish", { id, result, error });
    }
    for (const id of queue ?? []) void process(id).catch(() => {});
  }, [queue, ready, apply]);
}

export function AgentActivity({ workspace, onSettings }: { workspace: Snapshot; onSettings: () => void }) {
  const [open, setOpen] = useState(false);
  const [skillDialog, setSkillDialog] = useState(false);
  const data = useAccess((s) => s.data);
  useEffect(() => { if (!data?.enabled) setSkillDialog(false); }, [data?.enabled]);
  const configActivity = useAccess((s) => s.configActivity);
  const recentCalls = useAccess((s) => s.recentCalls);
  const observed = useObservedCommands(s => s.items);
  useEffect(() => {
    if (!recentCalls.length) return;
    const firstExpiry = Math.min(...recentCalls.map(item => item.until));
    const timer = setTimeout(() => useAccess.setState(state => ({
      recentCalls: state.recentCalls.filter(item => item.until > Date.now()),
    })), Math.max(0, firstExpiry - Date.now()));
    return () => clearTimeout(timer);
  }, [recentCalls]);
  const { t } = useTranslation("tunnel");
  const pending = data?.pending ?? [];
  const rows = new Map<string, { decision?: Pending; task?: ProjectTask; operation?: RunningOperation; invocation?: RunningOperation; shell?: typeof observed[number]; recent?: boolean }>();
  for (const decision of pending) {
    const key = decision.owner ?? decision.id;
    if (!rows.has(key)) rows.set(key, { decision });
  }
  for (const task of data?.tasks ?? []) {
    if (task.control !== "active" || !task.current) continue;
    const row = rows.get(task.owner) ?? {};
    if (!row.task || (task.currentAge ?? 0) < (row.task.currentAge ?? 0)) row.task = task;
    rows.set(task.owner, row);
  }
  for (const operation of data?.running ?? []) {
    const row = rows.get(operation.owner) ?? {};
    if (!row.task || operation.age < (row.task.currentAge ?? 0)) row.operation = operation;
    rows.set(operation.owner, row);
  }
  for (const operation of Object.values(configActivity.items).sort((a, b) => a.order - b.order)) {
    const row = rows.get(operation.owner) ?? {};
    if (operation.verb) row.invocation = operation;
    else row.operation = operation;
    rows.set(operation.owner, row);
  }
  for (const shell of observed) {
    const owner = data?.terminalOwners?.[shell.session];
    if (!owner) continue;
    const row = rows.get(owner) ?? {};
    row.shell = shell;
    rows.set(owner, row);
  }
  const activeCount = rows.size;
  for (const {call} of recentCalls) {
    if (data?.enabled && !rows.has(call.owner))
      rows.set(call.owner, { invocation: call, recent: true });
  }
  const focused = rows.get(pending[0]?.owner ?? "") ??
    Array.from(rows.values()).sort((a, b) => Number(!!a.recent) - Number(!!b.recent) || (b.invocation?.order ?? 0) - (a.invocation?.order ?? 0))[0];
  function serviceOperation(row: NonNullable<typeof focused>) {
    const runtime = (row.decision ?? row.operation)?.summary?.runtime;
    const target = (row.decision ?? row.operation)?.activityTarget ?? row.invocation?.activityTarget;
    if (target?.kind !== "service") return;
    const service = workspace.services?.find(s => s.id === target.id);
    if (!service) return;
    return {service, action: service.actions.find(a => a.id === runtime?.resource.action)};
  }
  function targetFor(row: NonNullable<typeof focused>) {
    const resolved = serviceOperation(row);
    if (resolved) {
      const {service, action} = resolved;
      if (action && (row.decision || !["start","stop","restart"].includes(action.kind)))
        return [serviceActionLabel(action, key => t(key, {ns:"commands"})), service.name].join(" · ");
      return service.name;
    }
    if (row.decision) {
      if (row.decision.kind === "auth") return row.decision.prompt?.endpoint ?? row.decision.target?.name;
      const argv = row.decision.summary?.runtime?.resource.argv;
      return argv ? displayCommand(argv) : t(requestAction(row.decision));
    }
    if (row.shell && !row.operation && !row.task) return row.shell.command;
    const resource = row.operation?.summary?.runtime?.resource;
    if (resource?.argv) return displayCommand(resource.argv);
    if (row.invocation?.detail?.argv) return displayCommand(row.invocation.detail.argv);
    if (row.invocation?.detail?.path) return row.invocation.detail.path;
    const transferTarget = resource?.source || resource?.local || resource?.remote;
    return resource?.command || resource?.path || agentServiceActionLabel(resource?.action, resource?.label) || resource?.name || transferTarget ||
      row.operation?.configuration?.map(c => c.name).filter(Boolean).join(" · ") ||
      (row.task?.current ? [t(projectActionKey(row.task.current.action)), row.task.current.path].filter(Boolean).join(" · ") : undefined);
  }
  function verbFor(row: NonNullable<typeof focused>) {
    if (row.operation?.phase === "waiting_for_input") return "terminal request-input";
    if (row.invocation?.verb === "task wait" || row.invocation?.verb === "operation wait") return row.invocation.verb;
    const action = serviceOperation(row)?.action;
    if (action && ["start","stop","restart"].includes(action.kind)) return "service " + action.kind;
    const edit = row.operation?.configuration?.[0]?.action;
    if (edit === "addDiscoveredHosts" || edit === "create") return "host add";
    if (edit === "addService") return "service add";
    if (edit === "addForward") return "forward add";
    const runtime = row.operation?.summary?.runtime;
    if (runtime) {
      const verbs: Partial<Record<Capability, string>> = {
        query: "exec", execrisk: "exec", terminalread: "terminal read", terminalsend: "terminal send", terminalexecute: "terminal send", runservice: "service run", themecreate: "theme create", themeedit: "theme edit", themedelete: "theme delete", themeread: "theme list", themeswitch: "theme use",
        upload: runtime.resource.sourceRoute ? "transfer between" : "transfer upload", download: "transfer download",
        fileread: runtime.resource.kindOfFileOp === "list" ? "file list" : "file read",
        filewrite: "file write", filedelete: "file delete local", openservice: "service open", openproxybrowser: "forward open-browser",
        runlocal: "forward start", runremote: "forward start", rundynamic: "forward start",
      };
      if (verbs[runtime.cap]) return verbs[runtime.cap];
    }
    if (row.operation?.configuration) return "config apply";
    if (row.task?.current) return "task " + row.task.current.action;
    if (row.shell) return "exec";
    return row.invocation?.verb;
  }
  function iconFor(row: NonNullable<typeof focused>) {
    if ((row.decision ?? row.operation)?.summary?.runtime?.resource.localTarget)
      return <MonitorIcon className="size-4" aria-hidden="true" />;
    const target = row.decision ? row.decision.activityTarget :
      row.operation?.activityTarget ?? (row.shell ? { kind: "host" as const, id: row.shell.host } : row.invocation?.activityTarget);
    if (row.decision?.adding || (row.decision?.summary?.changes?.host && !row.decision.summary.changes.hostId))
      return <ServerPlusIcon className="size-4" aria-hidden="true" />;
    return activityResourceIcon(workspace, target);
  }
  const hasActivity = rows.size > 0;
  const { snapshot: skill, failed: skillFailed } = useSkillSnapshot(desktop && open && !hasActivity);
  const cliLink = data?.cliLink;
  const cliNeedsLink = cliLink === "install" || cliLink === "occupied";
  const label = t("agentAccess.activityCount", { tasks: activeCount, pending: pending.length });
  const risk = pending[0]?.risk;
  function waitingFor(decision?: Pending, operation?: RunningOperation): ActivityWait | undefined {
    if (decision?.kind === "auth") return decision.prompt?.fingerprint ? "fingerprint" : "authentication";
    if (decision) return "approval";
    if (operation?.phase === "waiting_for_input") return "terminalInput";
    if (operation?.phase === "waiting_for_transfer")
      return operation.transferPhase === "conflict" ? "transferConflict" : "transferPaused";
  }
  return (
    <Popover open={open} onOpenChange={(next, event) => {
      if (skillDialog) event.cancel();
      else setOpen(next);
    }}>
      <PopoverTrigger
        render={
          <Button
            variant="ghost"
            size="sm"
            className="gap-1 px-1.5"
            data-agent-activity-entry=""
            title={activeCount ? label : t("agentAccess.activity")}
            aria-label={activeCount ? label : t("agentAccess.activity")}
          />
        }
      >
        {focused ? (
          <ActivityLine
            compact
            outcome={focused.recent ? focused.invocation?.outcome : undefined}
            recent={focused.recent}
            resourceIcon={iconFor(focused)}
            announce={!open}
            verb={verbFor(focused)}
            target={targetFor(focused)}
            waitingFor={waitingFor(focused.decision, focused.operation)}
          />
        ) : <BotMessageSquareIcon aria-hidden="true" />}
        {activeCount > 0 && (
          <Badge
            variant={risk === "danger" ? "destructive" : "secondary"}
            className={`h-4 min-w-4 px-1 text-[10px] tabular-nums ${risk === "attention" ? "text-[var(--oria-color-warning)]" : ""}`}
            aria-hidden="true"
          >
            {activeCount}
          </Badge>
        )}
      </PopoverTrigger>
      <PopoverContent
        align="end"
        className="agent-activity max-h-[min(70dvh,36rem)] w-96 max-w-[calc(100vw-1rem)] overflow-y-auto"
      >
        <div className="flex items-center justify-between gap-2">
          <PopoverTitle>{t("agentAccess.activity")}</PopoverTitle>
          <Button
            size="icon-sm"
            variant="ghost"
            aria-label={t("agentAccess.title")}
            title={t("agentAccess.title")}
            onClick={() => {
              setOpen(false);
              onSettings();
            }}
          >
            <BoltIcon aria-hidden="true" />
          </Button>
        </div>
        {!hasActivity && (data ? (
          <ItemGroup data-agent-onboarding="" className="gap-0 divide-y divide-border-strong/15">
            <div role="listitem" data-agent-onboarding-row="cli">
              <Toggle
                name={t("agentAccess.enable")}
                value={data.enabled}
                update={(enabled) => void edit("enable", { enabled })}
              />
              {data.enabled && !data.available && <p className="px-3 pb-2 text-xs" role="status">{t("agentAccess.unavailable")}</p>}
              {data.enabled && data.available && cliNeedsLink && (
                <div className="px-3 pb-2"><CliLinkAction link={cliLink} onInstall={refresh} /></div>
              )}
            </div>
            <AgentSkillRow disabled={!data.enabled} snapshot={skill} failed={skillFailed} onOpen={() => setSkillDialog(true)} />
            <AgentPromptRow disabled={!data.enabled} />
          </ItemGroup>
        ) : <PageEmptyState compact icon={<BotMessageSquareIcon />} title={t("agentAccess.noActivity")} />)}
        {hasActivity && (
          <ul className="grid gap-2">
            {Array.from(rows, ([owner, { decision, operation, task, invocation, shell, recent }]) => {
              if (decision) {
                const project = data?.tasks.find((item) => item.owner === owner && item.control === "active" &&
                  (item.pendingId === decision.id || item.id === (decision.taskId ?? decision.summary?.taskId)));
                return (
                  <li key={owner} data-agent-row={owner} id={"agent-request-" + decision.id} tabIndex={-1} className="agent-request-card">
                    <RequestHeading request={decision} resourceIcon={iconFor({decision})} />
                    {invocation && <code data-cli-verb={invocation.verb} className="text-xs">oriassh {invocation.verb}</code>}
                    <RequestBody key={decision.id} request={decision} />
                    {project && <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="truncate text-xs">{project.spec.name}</span><TaskActions task={project} />
                    </div>}
                  </li>
                );
              }
              const command = operation?.phase === "waiting_for_input" ? operation.verb : invocation?.verb;
              const resource = operation?.summary?.runtime?.resource;
              const action = operation?.summary?.runtime
                ? runtimeAction(operation.summary.runtime)
                : projectActionKey(task?.current?.action ?? "active");
              const target = operation ? resource?.localTarget ? t("local") : operation.summary?.target?.name : task?.endpoint.name;
              const labels = operation?.configuration;
              const title = labels?.map(({ action }) => action === "addService" ? t("addService", {ns:"commands"})
                : action === "addForward" ? t("add") : t("agentAccess." + action)).join(" · ") || (operation || task ? t(action) : `oriassh ${invocation?.verb}`);
              const detail = operation
                ? labels?.map(item => item.name).filter(Boolean).join(" · ") || resource?.command || resource?.path || [agentServiceActionLabel(resource?.action, resource?.label), resource?.name].filter(Boolean).join(" · ") ||
                  [resource?.source ?? resource?.local, resource?.destination ?? resource?.remote].filter(Boolean).join(" → ")
                : task?.current?.path;
              const wait = waitingFor(undefined, operation);
              const phase = operation?.phase === "connecting" ? t("connecting") : t("agentAccess.active");

              const percent = operation?.total && operation.total > 0 && operation.bytes != null
                ? Math.min(100, Math.floor(100 * operation.bytes / operation.total)) : undefined;
              return (
                <li key={owner} data-agent-row={owner} className="agent-activity-card grid gap-1.5 rounded-lg p-3">
                  <div className="flex items-center gap-2">
                    <AgentAvatar owner={owner} />
                    <strong className="min-w-0 flex-1 truncate">{operation?.name ?? task?.agent ?? shell?.name ?? invocation?.name}</strong>
                    {!recent && !wait && <span className="text-xs text-muted-foreground">{phase}</span>}
                  </div>
                  <Trace role="status" aria-atomic="true">
                    <ActivityLine outcome={recent ? invocation?.outcome : undefined} recent={recent} resourceIcon={iconFor({operation, task, invocation, shell})} verb={verbFor({operation, task, invocation, shell})} target={targetFor({operation, task, invocation, shell}) || (!wait && (operation || task) ? title : undefined)} waitingFor={wait} />
                  </Trace>
                  {command && <code data-cli-verb={command} className="text-xs text-muted-foreground">oriassh {command}</code>}
                  {target && <span className="truncate text-xs text-muted-foreground">{target}</span>}
                  {detail && detail !== targetFor({operation, task, invocation, shell}) && <code className="line-clamp-2 break-all text-xs" title={detail} dir="auto">{detail}</code>}
                  {percent != null && <div className="flex items-center gap-2">
                    <Progress value={percent} aria-label={title} /><span className="text-xs tabular-nums">{percent}%</span>
                  </div>}
                  {!operation && task && <TaskActions task={task} />}
                </li>
              );
            })}
          </ul>
        )}
      </PopoverContent>
      {skillDialog && data?.enabled && skill && <AgentSkillDialog snapshot={skill} close={() => setSkillDialog(false)} />}
    </Popover>
  );
}

function HostIdentity({ host, agent }: { host: Host; agent?: Agent }) {
  const policy = agent?.accountPolicies[host.id];
  const user = policy?.accounts.find(item => item.id === policy.defaultLogin)?.user;
  return (
    <span className="agent-host-identity">
      <span className="agent-host-icon">
        <HostIcon appearance={host.appearance} />
      </span>
      <span className="min-w-0">
        <strong>{host.name}</strong>
        <small dir="ltr">
          {user ? user + "@" : ""}{host.address}:{host.port}
        </small>
      </span>
    </span>
  );
}
function NewHostAccessField({ value, update }: { value: Mode; update: (value: Mode) => void }) {
  const { t } = useTranslation("tunnel");
  const saving = useAccess(s => s.saving);
  const id = useId();
  const items = (["ask", "allow", "deny"] as const).map(value => ({
    value, label: t("agentAccess.newHostAccessMode." + value),
  }));
  return (
    <Item className="flex-wrap">
      <ItemContent>
        <ItemTitle className="gap-1.5">
          <Label htmlFor={id}>{t("agentAccess.newHostAccess")}</Label>
          <PermissionDescription name={t("agentAccess.newHostAccess")} description={t("agentAccess.newHostAccessHint." + value)} descriptionId={id + "-hint"} />
        </ItemTitle>
      </ItemContent>
      <ItemActions>
        <Select value={value} items={items} disabled={saving} onValueChange={mode => {
          if (mode) update(mode);
        }}>
          <SelectTrigger id={id} aria-describedby={id + "-hint"}><SelectValue /></SelectTrigger>
          <SelectContent fitOptions>
            {items.map(item => <SelectItem key={item.value} value={item.value}>{item.label}</SelectItem>)}
          </SelectContent>
        </Select>
      </ItemActions>
    </Item>
  );
}

function SshPolicies({ agent, hosts }: { agent: Agent; hosts: Host[] }) {
  const { t } = useTranslation("tunnel");
  const revision = useAccess(s => s.data?.revision);
  const saving = useAccess(s => s.saving);
  const cancel = useRef<HTMLButtonElement>(null);
  const scopeLabel = useId();
  const [selectedHost, setSelectedHost] = useState("");
  const host = hosts.find(item => item.id === selectedHost) ?? hosts[0];
  const scopeItems = [
    { value: "all", label: t("agentAccess.uniformHosts") },
    { value: "individual", label: t("agentAccess.individualHosts") },
  ];
  const [review, setReview] = useState<{ key: string; revision: number; clear: boolean }>();
  const modes = { deny: 0, ask: 1, allow: 2 };
  const hasOverrides = Object.keys(agent.hostPresets).length > 0 ||
    Object.values(agent.hosts).some(rules => sshGroups.some(group => group.caps.some(cap => rules[cap]))) ||
    Object.values(agent.accountPolicies).some(policy => policy.accounts.some(account =>
      account.managed || account.serviceAccess || Object.keys(account.modes).length || account.fixedCommands.length ||
      Object.values(account.serviceActions).some(actions => Object.keys(actions).length)));
  const effects = hosts.flatMap(host => {
    const directions = new Set<"expanded" | "reduced">();
    const compare = (current?: Mode, next?: Mode) => {
      if (current && next && current !== next) directions.add(modes[current] < modes[next] ? "expanded" : "reduced");
    };
    const changes = (actual: Partial<Record<Permission, Mode>>) => {
      for (const group of sshGroups) {
        for (const cap of group.caps) compare(actual[cap], agent.sshDefaults[cap]);
      }
    };
    const accounts = agent.accountPolicies[host.id]?.accounts ?? [];
    if (agent.visibility[host.id]?.mode !== "deny") changes(agent.effectiveSsh[host.id] ?? {});
    const accountChanges = accounts.flatMap(account => {
      const removed: string[] = [];
      if (review?.clear && account.managed) removed.push(t("agentAccess.simpleClearManaged"));
      if (review?.clear && account.serviceAccess) removed.push(t("agentAccess.simpleClearServices"));
      if (account.mode === "deny" || account.transit || agent.visibility[host.id]?.mode === "deny") {
        return removed.length ? [{ account, labels: removed }] : [];
      }
      const differences = new Set<"expanded" | "reduced">();
      const bounded = (mode?: Mode) => mode && modes[mode] > modes[account.mode] ? account.mode : mode;
      const nextMode = (cap: Capability) => account.managed && !review?.clear
        ? agent.generalModes[cap] ?? "allow"
        : bounded(agent.sshDefaults[cap]);
      for (const group of sshGroups) {
        for (const cap of group.caps) {
          const current = account.effectiveModes[cap];
          const next = nextMode(cap);
          if (current && next && current !== next) differences.add(modes[current] < modes[next] ? "expanded" : "reduced");
        }
      }
      for (const actions of Object.values(account.effectiveServiceActions ?? account.serviceActions)) {
        for (const mode of Object.values(actions)) {
          const next = nextMode("runservice");
          if (next && next !== mode) differences.add(modes[mode] < modes[next] ? "expanded" : "reduced");
        }
      }
      const fixedAffected = account.fixedCommands.length && nextMode("exec") !== "allow";
      if (fixedAffected) differences.add("reduced");
      const labels = [...differences].map(value => t("agentAccess." + value)).concat(removed);
      return labels.length ? [{ account, labels }] : [];
    });
    return directions.size || accountChanges.length ? [{ host, directions: [...directions], accountChanges }] : [];
  });
  function openReview(clear: boolean) {
    if (revision != null) setReview({ key: agent.permissionPreview, revision, clear });
  }
  function switchScope(value: string) {
    if (revision == null || saving || (value === "all") === agent.unifiedSsh) return;
    if (value === "all") openReview(false);
    else void edit("sshPolicyScope", { agent: agent.id, unified: false, preview: agent.permissionPreview });
  }
  return (
    <>
      <Tabs defaultValue="default" className="min-w-0 gap-4">
        <TabsList variant="soft" className="max-w-full justify-start overflow-x-auto" aria-label={t("agentAccess.sshPermissions")}>
          <TabsTrigger value="default">{t("agentAccess.defaultPermissionSection")}</TabsTrigger>
          <TabsTrigger value="host">{t("agentAccess.hostPermissionSection")}</TabsTrigger>
          <TabsTrigger value="account">{t("agentAccess.accountPermissionSection")}</TabsTrigger>
        </TabsList>
        <TabsContent value="default" className="grid gap-3">
          <PolicyPreset agent={agent} scope="ssh" hosts={hosts} />
          <ItemGroup className={panelClassName}>
            <Item className="flex-wrap">
              <ItemContent>
                <ItemTitle className="gap-1.5">
                  <Label htmlFor={scopeLabel}>{t("agentAccess.sshSettingsScope")}</Label>
                  <PermissionDescription name={t("agentAccess.sshSettingsScope")} description={t("agentAccess.sshSettingsScopeHint")} descriptionId={scopeLabel + "-hint"} />
                </ItemTitle>
              </ItemContent>
              <ItemActions>
                <Select value={agent.unifiedSsh ? "all" : "individual"} items={scopeItems}
                  disabled={saving} onValueChange={scope => { if (scope) switchScope(scope); }}>
                  <SelectTrigger id={scopeLabel} aria-describedby={scopeLabel + "-hint"}><SelectValue /></SelectTrigger>
                  <SelectContent fitOptions>
                    {scopeItems.map(item => <SelectItem key={item.value} value={item.value}>{item.label}</SelectItem>)}
                  </SelectContent>
                </Select>
              </ItemActions>
            </Item>
            <NewHostAccessField value={agent.effectiveHostDefault}
              update={mode => void edit("hostDefault", { agent: agent.id, mode })} />
          </ItemGroup>
          <PermissionGroups agent={agent} ssh />
          {hasOverrides && <Button variant="outline" size="sm" className="justify-self-start" disabled={saving} onClick={() => openReview(true)}>
            {t("agentAccess.clearSshOverrides")}
          </Button>}
        </TabsContent>
        {(["host", "account"] as const).map(section => (
          <TabsContent key={section} value={section} className="grid gap-3">
            {host ? (
              <>
                <PermissionHostPicker agent={agent} host={host} hosts={hosts} select={setSelectedHost} />
                {section === "host"
                  ? <HostOperations key={host.id} agent={agent} host={host} />
                  : <AccountPolicies key={host.id} agent={agent} host={host} />}
              </>
            ) : <p className="text-sm text-muted-foreground">{t("agentAccess.noSshHosts")}</p>}
          </TabsContent>
        ))}
      </Tabs>
      {review && (
        <Modal
          title={t(review.clear ? "agentAccess.clearSshOverrides" : "agentAccess.switchUniform")}
          description={t(review.clear ? "agentAccess.clearSshOverridesHint" : "agentAccess.uniformWarning", { name: agent.name })}
          close={() => setReview(undefined)}
          initialFocus={cancel}
        >
          {effects.length > 0 && (
            <ul className="max-h-48 list-disc overflow-auto ps-5 text-sm">
              {effects.map(effect => (
                <li key={effect.host.id}>
                  {effect.host.name} {effect.directions.map(value => t("agentAccess." + value)).join(" · ")}
                  {effect.accountChanges.length > 0 && <ul className="ps-4">
                    {effect.accountChanges.map(entry => (
                      <li key={entry.account.id}>{entry.account.user} · {entry.labels.join(" · ")}</li>
                    ))}
                  </ul>}
                </li>
              ))}
            </ul>
          )}
          <ModalActions>
            <Button ref={cancel} variant="ghost" onClick={() => setReview(undefined)}>{t("cancel")}</Button>
            <Button disabled={saving} variant={review.clear ? "destructive" : "default"} onClick={async () => {
              const fields = { agent: agent.id, preview: review.key };
              const saved = review.clear
                ? await edit("clearSshOverrides", fields, review.revision)
                : await edit("sshPolicyScope", { ...fields, unified: true }, review.revision);
              if (saved) setReview(undefined);
            }}>{t(review.clear ? "agentAccess.clearSshOverrides" : "agentAccess.switchUniform")}</Button>
          </ModalActions>
        </Modal>
      )}
    </>
  );
}

function PermissionHostPicker({ agent, host, hosts, select }: {
  agent: Agent; host: Host; hosts: Host[]; select: (id: string) => void;
}) {
  const { t } = useTranslation("tunnel");
  const items = hosts.map((h) => ({
    value: h.id,
    label: endpointLabel({
      ...h,
      user: agent.accountPolicies[h.id]?.accounts.find(item => item.id === agent.accountPolicies[h.id].defaultLogin)?.user ?? "",
    }),
  }));
  return (
    <SettingsSection title={t("hosts")}>
      {hosts.length === 1 ? (
          <HostIdentity host={host} agent={agent} />
        ) : (
          <Select
            items={items}
            value={host.id}
            onValueChange={(id) => { if (id) select(id); }}
          >
            <SelectTrigger
              className="w-full data-[size=default]:h-auto"
              aria-label={t("hosts")}
            >
              <HostIdentity host={host} agent={agent} />
            </SelectTrigger>
            <SelectContent fitOptions>
              {hosts.map((h) => (
                <SelectItem key={h.id} value={h.id}>
                  <HostIdentity host={h} agent={agent} />
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
    </SettingsSection>
  );
}

function LocalDirectories({ agent }: { agent: Agent }) {
  const { t } = useTranslation("tunnel");
  const { saving, data } = useAccess();
  return (
    <ItemGroup className={panelClassName}>
      <Item>
        <ItemContent>
          <ItemTitle>
            <span className="agent-host-identity">
              <span className="agent-host-icon" aria-hidden="true">
                <MonitorIcon className="size-4" />
              </span>
              <strong>{t("local")}</strong>
            </span>
            <PermissionDescription
              name={t("local")}
              description={t("agentAccess.localDirectoriesHint")}
            />
          </ItemTitle>
        </ItemContent>
        <ItemActions>
          <Button
            variant="ghost"
            size="sm"
            disabled={saving}
            onClick={async () => {
              if (!data) return;
              try {
                const selected = await invoke<string[]>("file_pick", {
                  folder: true,
                });
                if (selected.length)
                  await edit(
                    "localDirectories",
                    { agent: agent.id, paths: selected, add: true },
                    data.revision,
                  );
              } catch (error) {
                toast.add({ type: "error", title: agentErrorMessage(error) });
              }
            }}
          >
            <PlusIcon />
            {t("agentAccess.addRoot")}
          </Button>
        </ItemActions>
      </Item>
      {agent.localDirectories.map((path) => (
        <Item key={path}>
          <FolderIcon
            aria-hidden="true"
            className="size-4 shrink-0 text-muted-foreground"
          />
          <ItemContent>
            <code className="break-all text-xs" dir="ltr">
              {path}
            </code>
          </ItemContent>
          <ItemActions>
            <Button
              variant="ghost"
              size="icon-sm"
              disabled={saving}
              aria-label={t("agentAccess.revoke") + " · " + path}
              onClick={() =>
                void edit("localDirectories", {
                  agent: agent.id,
                  paths: [path],
                  add: false,
                })
              }
            >
              <XIcon />
            </Button>
          </ItemActions>
        </Item>
      ))}
    </ItemGroup>
  );
}

function HostDirectories({
  agent,
  host,
  hosts,
  runs,
}: {
  agent: Agent;
  host: Host;
  hosts: Host[];
  runs: ProjectTask[];
}) {
  const { t } = useTranslation("tunnel");
  const [adding, setAdding] = useState(false);
  const [selected, setSelected] = useState("");
  const savedHost = hosts.find((candidate) => candidate.id === host.id) ?? host;
  const saving = useAccess((s) => s.saving);
  const policy = agent.accountPolicies[host.id];
  const accounts = policy?.accounts.filter(item => item.mode !== "deny" && !item.transit) ?? [];
  const account = accounts.find(item => item.id === selected)
    ?? accounts.find(item => item.id === policy?.defaultLogin)
    ?? accounts[0];
  const blockedReason = !policy
    ? "directoryHostUnavailable"
    : agent.visibility[host.id]?.mode === "deny"
      ? "directoryHostDenied"
      : !account
        ? "directoryAccountRequired"
        : null;
  const editable = blockedReason === null;
  const workspaces = agent.supportsManagedAccounts ? account?.directories ?? []
    : [...new Set([agent.directories, agent.projectRoots, agent.roots, agent.writeRoots].flatMap(group => group?.[host.id] ?? []))];
  const paths = [...workspaces].sort((a, b) => a.localeCompare(b));
  const finished = runs.filter((task) => task.control !== "active" && !task.current && !task.pendingId);
  const target = { agent: agent.id, host: host.id, login: account?.id };
  const browseHost = account ? { ...savedHost, defaultLoginId: account.id } : savedHost;
  const endpoint = resolvedLogin(savedHost, account?.id) ?? savedHost;
  const browseHosts = hosts.map(h => {
    const transit = agent.accountPolicies[h.id]?.accounts.filter(item => item.transit && item.mode === "allow");
    return transit?.length === 1 ? resolvedLogin(h, transit[0].id) ?? h : h;
  });
  const choices = accounts.map(item => ({ value: item.id, label: [item.label, item.user].filter(Boolean).join(" · ") }));
  return (
    <ItemGroup className={panelClassName}>
      <Item>
        <ItemContent>
          <HostIdentity host={savedHost} agent={agent} />
          {blockedReason && <ItemDescription>{t("agentAccess." + blockedReason)}</ItemDescription>}
        </ItemContent>
        {editable && (
          <ItemActions>
            <Button
              variant="ghost"
              size="sm"
              disabled={saving}
              onClick={() => setAdding(true)}
            >
              <PlusIcon />
              {t("agentAccess.addRoot")}
            </Button>
          </ItemActions>
        )}
      </Item>
      {editable && account && (
        <Item>
          <ItemContent><ItemTitle>{t("agentAccess.accountAccess")}</ItemTitle></ItemContent>
          <ItemActions>
            <Select value={account.id} items={choices} disabled={saving || adding} onValueChange={id => { if (id) setSelected(id); }}>
              <SelectTrigger aria-label={t("agentAccess.accountAccess")}><SelectValue /></SelectTrigger>
              <SelectContent fitOptions>{choices.map(item => <SelectItem key={item.value} value={item.value}>{item.label}</SelectItem>)}</SelectContent>
            </Select>
          </ItemActions>
        </Item>
      )}
      {paths.map((path) => (
          <Item key={path}>
            <FolderIcon
              aria-hidden="true"
              className="size-4 shrink-0 text-muted-foreground"
            />
            <ItemContent>
              <code className="break-all text-xs" dir="ltr">
                {path}
              </code>
            </ItemContent>
            <ItemActions>
              <Button
                variant="ghost"
                size="icon-sm"
                disabled={saving}
                aria-label={t("agentAccess.revoke") + " · " + path}
                onClick={() =>
                  agent.supportsManagedAccounts
                    ? void edit("workspaceDirectoryAs", { ...target, path })
                    : void edit("workspaceDirectory", { agent: agent.id, host: host.id, path })
                }
              >
                <XIcon />
              </Button>
            </ItemActions>
          </Item>
        ))}
      {runs.length > 0 && (
        <Item>
          <ItemContent className="min-w-0">
            <div className="flex items-center justify-between gap-2">
              <ItemTitle>{t("agentAccess.runHistory")}</ItemTitle>
              {finished.length > 0 && <Button type="button" variant="ghost" size="sm"
                onClick={() => void taskControl({action:"clearHistory", owner:agent.id, host:host.id, ids:finished.map(task => task.id)})}>
                {t("agentAccess.clearFinished")}
              </Button>}
            </div>
            {runs.map((task) => (
              <TaskRecord key={task.id} task={task} />
            ))}
          </ItemContent>
        </Item>
      )}
      {editable && adding && (
        <RemoteFolderPicker
          key={account?.id}
          host={browseHost}
          hosts={browseHosts}
          agent={agent.id}
          title={t("agentAccess.addRoot")}
          description={agent.name + " · " + endpointLabel(endpoint)}
          confirmLabel={t("agentAccess.addRoot")}
          selectionIssue={(path) => {
            if (workspaces.includes(path))
              return t("agentAccess.directoryAlreadyAdded");
            if (
              path === "/" ||
              path
                .split("/")
                .some((name) =>
                  [
                    ".git",
                    ".ssh",
                    ".aws",
                    ".gnupg",
                    ".codex",
                    ".agents",
                  ].includes(name),
                )
            )
              return t("agentAccess.directoryUnavailable");
          }}
          select={(path, route) =>
            edit("workspaceDirectoryAs", { ...target, path, route })
          }
          close={() => setAdding(false)}
        />
      )}
    </ItemGroup>
  );
}

function PolicyPreset({ agent, scope, host, hosts = [] }: {
  agent: Agent;
  scope: "default" | "software" | "ssh" | "host" | "local";
  host?: Host;
  hosts?: Host[];
}) {
  const { t } = useTranslation("tunnel");
  const label = useId();
  const saving = useAccess(s => s.saving);
  const revision = useAccess(s => s.data?.revision);
  const cancel = useRef<HTMLButtonElement>(null);
  const [review, setReview] = useState<{
    key: string;
    revision: number;
    accounts: Record<string, string>;
    futureAccess: Mode;
  }>();
  const value = scope === "default" ? agent.defaultPreset : scope === "software" ? agent.softwarePreset
    : scope === "ssh" ? agent.sshPreset
      : scope === "local" ? agent.localPreset
        : host && agent.hostPresets[host.id];
  const items: { value: Preset | "inherit"; label: string }[] = presets.map(value => ({
    value,
    label: t("agentAccess.presets." + value),
  }));
  if (scope === "host") items.unshift({
    value: "inherit",
    label: [t("agentAccess.permissionOrigin.default"), t("agentAccess.presets." + agent.sshPreset)].join(" · "),
  });
  if (scope === "local") items.unshift({
    value: "inherit",
    label: t("agentAccess.defaultValue", { mode: t("agentAccess.presets.highRisk") }),
  });
  const name = t("agentAccess." + scope + "Preset");
  const counts = scope === "local" ? Object.keys(agent.localModes).length
    : scope === "host" ? Object.keys(agent.hosts[host!.id] ?? {}).length
    : Object.keys(agent.generalModes).filter(cap => (scope === "ssh") === sshGroups.some(group => (group.caps as readonly string[]).includes(cap))).length
      + (scope === "software" ? Object.keys(agent.inventoryModes ?? {}).length + Number(!!agent.createOverride) : 0);

  function submit(preset: Preset | null, preview?: string, baseline?: number) {
    if (scope === "default") return edit("policyPresets", { agent: agent.id, software: preset, ssh: preset, local: preset, preview }, baseline);
    return edit(scope + "Preset", { agent: agent.id, host: host?.id, preset, preview }, baseline);
  }
  return (
    <>
      <ItemGroup className={panelClassName}>
        <Item className="flex-wrap">
          <ItemContent>
            <ItemTitle><Label id={label}>{name}</Label></ItemTitle>
            {scope === "default" && <ItemDescription className="line-clamp-none">{t("agentAccess.defaultPresetHint")}</ItemDescription>}
            {scope !== "default" && counts > 0 && <small className="text-muted-foreground">{t("agentAccess.exceptions", { count: counts })}</small>}
          </ItemContent>
          <ItemActions className="min-w-0">
            <Select
              items={items}
              value={value ?? (scope === "default" ? null : "inherit")}
              disabled={saving}
              onValueChange={value => {
                if (!value || revision == null) return;
                if (value === "full") setReview({
                  key: agent.permissionPreview, revision, accounts: {}, futureAccess: agent.effectiveHostDefault,
                });
                else if (value === "inherit" || presets.includes(value as Preset)) {
                  void submit(value === "inherit" ? null : value as Preset, agent.permissionPreview, revision);
                }
              }}
            >
              <SelectTrigger aria-labelledby={label} className={value === "full" ? "max-w-full text-destructive" : "max-w-full"}>
                <SelectValue placeholder={t("agentAccess.separatePresets")} />
              </SelectTrigger>
              <SelectContent fitOptions>
                {items.map(item => (
                  <SelectItem key={item.value} value={item.value} label={item.label} className={item.value === "full" ? "text-destructive focus:text-destructive" : undefined}>
                    {scope === "default" ? <span className="grid max-w-64 gap-0.5">
                      <span>{item.label}</span>
                      <span className="text-xs text-muted-foreground">{t("agentAccess.presetHelp." + item.value)}</span>
                    </span> : item.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </ItemActions>
        </Item>
      </ItemGroup>
      {review && (
        <Modal title={t("agentAccess.presets.full")} description={[agent.name, host?.name ?? name].join(" · ")} close={() => setReview(undefined)} initialFocus={cancel}>
          <p className="text-sm text-destructive">{t(scope === "default" ? "agentAccess.defaultFullRisk" : scope === "software" ? "agentAccess.softwareFullRisk"
            : scope === "local" ? "agentAccess.localFullRisk" : "agentAccess.sshFullRisk")}</p>
          {(scope === "default" || scope === "ssh" || scope === "host") && <TrustedScope agent={agent} hosts={host ? [host] : hosts} editable={scope === "ssh"} />}
          {scope === "ssh" && <TrustedAccounts agent={agent} hosts={hosts}
            selected={review.accounts} select={accounts => setReview({ ...review, accounts })}
            futureAccess={review.futureAccess} setFutureAccess={futureAccess => setReview({ ...review, futureAccess })}
          />}
          <ModalActions>
            <Button ref={cancel} variant="ghost" onClick={() => setReview(undefined)}>{t("cancel")}</Button>
            <Button disabled={saving} variant="destructive" onClick={async () => {
              const saved = scope === "ssh"
                ? await edit("policyPresets", {
                    agent: agent.id,
                    ssh: "full",
                    trustAccounts: review.accounts,
                    futureAccess: review.futureAccess !== agent.effectiveHostDefault ? review.futureAccess : undefined,
                    preview: review.key,
                  }, review.revision)
                : await submit("full", review.key, review.revision);
              if (saved) setReview(undefined);
            }}>{t("agentAccess.presets.full")}</Button>
          </ModalActions>
        </Modal>
      )}
    </>
  );
}

function TrustedScope({ agent, hosts, editable = false }: { agent: Agent; hosts: Host[]; editable?: boolean }) {
  const { t } = useTranslation("tunnel");
  const granted = hosts.filter(host =>
    agent.visibility[host.id]?.mode !== "deny" && agent.accountPolicies[host.id]?.accounts.some(item => item.mode === "allow" && !item.transit)
  );
  const future = t("agentAccess.newHostAccessMode." + agent.effectiveHostDefault);
  const globalAsks = sshGroups.flatMap(group => [...group.caps])
    .filter(cap => agent.generalModes[cap] === "ask");
  return (
    <div className="grid gap-2 text-sm">
      {granted.length > 0 ? (
        <ul className="max-h-40 overflow-auto">
          {granted.map(host => {
            const policy = agent.accountPolicies[host.id];
            const accounts = policy.accounts.filter(item => item.mode === "allow" && !item.transit);
            const hostAsks = Object.entries(agent.hosts[host.id] ?? {}).filter(([, value]) => value === "ask").map(([cap]) => cap);
            const rules = accounts.flatMap(account => {
              const asks = Object.entries(account.modes).filter(([, value]) => value === "ask").map(([cap]) => t("agentAccess." + cap));
              for (const service of policy.services) {
                for (const action of service.actions) {
                  if (account.serviceActions[service.id]?.[action.id] === "ask") {
                    asks.push(service.name + " · " + action.label);
                  }
                }
              }
              return asks.length ? [{ account, asks }] : [];
            });
            const preset = agent.hostPresets[host.id];
            return (
              <li key={host.id} className="pb-1">
                <strong>{host.name}</strong> · {accounts.map(item => item.user + (item.id === policy.defaultLogin ? " (" + t("agentAccess.agentDefault") + ")" : "")).join(", ")}
                {!agent.unifiedSsh && (
                  <div className="ps-3 text-xs text-muted-foreground">
                    {preset && <p>{t("agentAccess.hostPreset")} · {t("agentAccess.presets." + preset)}</p>}
                    {hostAsks.length > 0 && <p>{t("agentAccess.ask")} · {hostAsks.map(cap => t("agentAccess." + cap)).join(", ")}</p>}
                    {rules.map(({ account, asks }) => <p key={account.id}>{account.user} · {t("agentAccess.ask")} · {asks.join(", ")}</p>)}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      ) : !editable && <p>{t("agentAccess.noAllowedAccounts")}</p>}
      {globalAsks.length > 0 && <p>{t("agentAccess.sshDefaults")} · {t("agentAccess.ask")} · {globalAsks.map(cap => t("agentAccess." + cap)).join(", ")}</p>}
      {!editable && <p>{t("agentAccess.newHostAccess")} · {future}</p>}
    </div>
  );
}

function TrustedAccounts({ agent, hosts, selected, select, futureAccess, setFutureAccess }: {
  agent: Agent;
  hosts: Host[];
  selected: Record<string, string>;
  select: (accounts: Record<string, string>) => void;
  futureAccess: Mode;
  setFutureAccess: (mode: Mode) => void;
}) {
  const { t } = useTranslation("tunnel");
  const saving = useAccess(s => s.saving);
  const scopeId = useId();
  const available = hosts.flatMap(host => {
    const policy = agent.accountPolicies[host.id];
    const visibility = agent.visibility[host.id];
    if (!policy || policy.configured || (visibility?.explicit && visibility.mode === "deny") || !policy.accounts.length) return [];
    return [{ host, accounts: policy.accounts }];
  });
  return (
    <div className="grid min-w-0 gap-3">
      <ItemGroup className={panelClassName}>
        <NewHostAccessField value={futureAccess} update={setFutureAccess} />
      </ItemGroup>
      {available.length > 0 && (
        <fieldset className="grid min-w-0 gap-2">
          <legend className="mb-1 text-sm font-medium">{t("agentAccess.trustAddHosts")}</legend>
          <div className="grid max-h-52 gap-2 overflow-auto rounded-md border border-border p-2">
            {available.map(({ host, accounts }, index) => {
              const id = scopeId + "-host-" + index;
              const current = selected[host.id];
              const primary = accounts.find(account => account.id === host.defaultLoginId) ?? accounts[0];
              const options = accounts.map(account => ({
                value: account.id,
                label: [account.label, account.user].filter(Boolean).join(" · "),
              }));
              return (
                <div key={host.id} className="grid min-w-0 gap-1">
                  <div className="flex min-w-0 items-center gap-2">
                    <Checkbox id={id} checked={!!current} disabled={saving} onCheckedChange={checked => {
                      const next = { ...selected };
                      if (checked) next[host.id] = primary.id;
                      else delete next[host.id];
                      select(next);
                    }} />
                    <Label htmlFor={id} className="min-w-0 break-words">{host.name} · <bdi>{host.address}:{host.port}</bdi></Label>
                  </div>
                  {current && <div className="ms-6 min-w-0">
                    <Select value={current} items={options} disabled={saving} onValueChange={value => {
                      if (value) select({ ...selected, [host.id]: value });
                    }}>
                      <SelectTrigger className="w-full" aria-label={[host.name, t("agentAccess.accountAccess")].join(" · ")}><SelectValue /></SelectTrigger>
                      <SelectContent fitOptions>
                        {options.map(({ value, label }) => <SelectItem key={value} value={value}>{label}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </div>}
                </div>
              );
            })}
          </div>
        </fieldset>
      )}
    </div>
  );
}

function LocalPolicies({ agent }: { agent: Agent }) {
  const { t } = useTranslation("tunnel");
  const saving = useAccess(s => s.saving);
  const revision = useAccess(s => s.data?.revision);
  const cancel = useRef<HTMLButtonElement>(null);
  const [review, setReview] = useState<{ preview: string; revision: number }>();
  const submitAccess = (mode: Mode, preview = agent.permissionPreview, baseline = revision) =>
    edit("localAccess", { agent: agent.id, mode, preview }, baseline);
  return (
    <div className="grid gap-4">
      <ItemGroup className={panelClassName}>
        <ModeField
          name={t("agentAccess.localAccess")}
          description={t("agentAccess.localAccessHint")}
          value={agent.localAccess}
          update={mode => {
            if (mode === "allow" && revision !== undefined) {
              setReview({ preview: agent.permissionPreview, revision });
            } else {
              void submitAccess(mode);
            }
          }}
        />
      </ItemGroup>
      <PolicyPreset agent={agent} scope="local" />
      <PermissionGroups agent={agent} local />
      <FixedCommandRules agent={agent} />
      {review && (
        <Modal title={t("agentAccess.localAccess")} description={agent.name}
          close={() => setReview(undefined)} initialFocus={cancel}>
          <p className="text-sm text-destructive">{t("agentAccess.localExecutionRisk")}</p>
          <ModalActions>
            <Button ref={cancel} variant="ghost" onClick={() => setReview(undefined)}>{t("cancel")}</Button>
            <Button disabled={saving} variant="destructive" onClick={async () => {
              if (await submitAccess("allow", review.preview, review.revision)) setReview(undefined);
            }}>{t("agentAccess.allow")}</Button>
          </ModalActions>
        </Modal>
      )}
    </div>
  );
}

function AgentPolicies({
  agent,
  hosts,
  allHosts,
  tasks,
}: {
  agent: Agent;
  hosts: Host[];
  allHosts: Host[];
  tasks: ProjectTask[];
}) {
  const { t } = useTranslation("tunnel");
  return (
    <>
      <PolicyPreset scope="default" agent={agent} hosts={hosts} />
      <details className="editor-disclosure" data-advanced-permissions>
        <summary>{t("agentAccess.simpleAdvanced")}<ChevronDownIcon aria-hidden="true" size={16} /></summary>
        <div className="p-3">
          <AdvancedPolicies agent={agent} hosts={hosts} allHosts={allHosts} tasks={tasks} />
        </div>
      </details>
    </>
  );
}

function AdvancedPolicies({ agent, hosts, allHosts, tasks }: {
  agent: Agent; hosts: Host[]; allHosts: Host[]; tasks: ProjectTask[];
}) {
  const { t } = useTranslation("tunnel");
  return (
    <Tabs
      defaultValue="permissions"
      className="min-w-0 gap-4"
    >
      <TabsList variant="soft" className="max-w-full justify-start overflow-x-auto" aria-label={agent.name}>
        <TabsTrigger value="permissions">
          {t("agentAccess.generalPermissions")}
        </TabsTrigger>
        <TabsTrigger value="hosts">
          {t("agentAccess.sshPermissions")}
        </TabsTrigger>
        <TabsTrigger value="local">
          {t("local")}
        </TabsTrigger>
        <TabsTrigger value="directories">
          {t("agentAccess.directoryAccess")}
        </TabsTrigger>
      </TabsList>
      <TabsContent value="permissions">
        <div className="grid gap-4">
          <PolicyPreset agent={agent} scope="software" />
          <PermissionGroups agent={agent} />
        </div>
      </TabsContent>
      <TabsContent value="hosts">
        <div className="grid gap-4">
          <SshPolicies agent={agent} hosts={hosts} />
        </div>
      </TabsContent>
      <TabsContent value="local">
        <LocalPolicies agent={agent} />
      </TabsContent>
      <TabsContent value="directories" className="grid gap-4">
        <SettingsSection title={t("agentAccess.directoryAccess")} titleAccessory={
          <PermissionDescription name={t("agentAccess.directoryAccess")} description={t("agentAccess.directoryHint")} />
        }>
          <LocalDirectories agent={agent} />
          {hosts.map((h) => (
            <HostDirectories
              key={h.id}
              agent={agent}
              host={h}
              hosts={allHosts}
              runs={tasks.filter((task) => task.host === h.id)}
            />
          ))}
          {!hosts.length && (
            <p className="text-sm text-muted-foreground">
              {t("agentAccess.noSshHosts")}
            </p>
          )}
        </SettingsSection>
      </TabsContent>
    </Tabs>
  );
}

export function AgentAccess({
  hosts,
  allHosts = hosts,
  hostOnly = false,
}: {
  hosts: Host[];
  allHosts?: Host[];
  hostOnly?: boolean;
}) {
  const { data, error, saving } = useAccess();
  const { t } = useTranslation("tunnel");
  const [selection, select] = useState("");
  const heading = useRef<HTMLHeadingElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const focusAgent = useRef("");
  const agent = data?.enabled
    ? data.agents.find((a) => a.id === selection)
    : undefined;
  useEffect(() => {
    if (agent) heading.current?.focus();
    else if (focusAgent.current) {
      list.current
        ?.querySelector<HTMLButtonElement>(
          `[data-agent-id="${CSS.escape(focusAgent.current)}"] button`,
        )
        ?.focus();
      focusAgent.current = "";
    }
  }, [agent?.id]);
  if (!desktop || (hostOnly && !data?.enabled)) return null;
  if (!data) return error ? <p role="alert">{agentErrorMessage(error)}</p> : null;
  return (
    <section
      aria-label={t("agentAccess.title")}
      aria-busy={saving}
      className="grid min-w-0 content-start gap-4"
    >
      {error && <p role="alert">{agentErrorMessage(error)}</p>}
      {data.enabled && !data.available && (
        <p role="alert">{t("agentAccess.unavailable")}</p>
      )}
      {agent ? (
        <div data-agent-editor className="grid min-w-0 gap-4">
          <div className="flex min-w-0 items-center gap-2">
            <Button
              size="icon-sm"
              type="button"
              variant="ghost"
              aria-label={t("back", { ns: "files" })}
              onClick={() => select("")}
            >
              <ChevronLeftIcon />
            </Button>
            <h3
              ref={heading}
              tabIndex={-1}
              className="min-w-0 flex-1 truncate text-sm font-semibold outline-none"
            >
              {agent.name}
            </h3>
            {!hostOnly && (
              <Button
                size="sm"
                type="button"
                variant="ghost"
                className="text-muted-foreground hover:text-destructive"
                disabled={saving}
                onClick={() => void edit("revoke", { agent: agent.id })}
              >
                {t("agentAccess.unpair")}
              </Button>
            )}
          </div>
          {hostOnly && hosts[0] ? (
            <HostAccess key={hosts[0].id} agent={agent} host={hosts[0]} hosts={allHosts}
              runs={data.tasks.filter(task => task.owner === agent.id && task.host === hosts[0].id)} />
          ) : (
            <>
              <AgentPolicies
                agent={agent}
                hosts={hosts}
                allHosts={allHosts}
                tasks={data.tasks.filter((task) => task.owner === agent.id)}
              />
            </>
          )}
        </div>
      ) : (
        <>
          {!hostOnly && (
            <SettingsSection title={t("agentAccess.localCli")}>
              <ItemGroup className={panelClassName}>
                <Toggle
                  name={t("agentAccess.enable")}
                  value={data.enabled}
                  update={(enabled) => void edit("enable", { enabled })}
                />
                <AgentSkillSetting disabled={!data.enabled} />
                <AgentPromptRow disabled={!data.enabled} />
                {data.enabled && data.available && (
                  <CapabilityExamples
                    command={data.startCommand}
                    link={data.cliLink}
                    onInstall={refresh}
                  />
                )}
              </ItemGroup>
            </SettingsSection>
          )}
          {data.enabled && (
            <SettingsSection
              title={t(hostOnly ? "agentAccess.title" : "agentAccess.agents")}
            >
              <div ref={list} className={panelClassName}>
                {data.agents.length === 0 && (
                  <PageEmptyState
                    compact
                    icon={<BotMessageSquareIcon />}
                    title={t("agentAccess.empty")}
                  />
                )}
                {data.agents.map((a) => (
                  <div key={a.id} data-agent-id={a.id}>
                    <SettingsAction
                      icon={<AgentAvatar owner={a.id} />}
                      title={
                        data.agents.some(
                          (other) => other.id !== a.id && other.name === a.name,
                        )
                          ? a.name + " · " + a.id.slice(0, 8)
                          : a.name
                      }
                      opensDialog={false}
                      onClick={() => {
                        focusAgent.current = a.id;
                        select(a.id);
                      }}
                    />
                  </div>
                ))}
              </div>
            </SettingsSection>
          )}
        </>
      )}
    </section>
  );
}
