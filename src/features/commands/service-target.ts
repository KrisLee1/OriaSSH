import type { CommandRun, Host, RemoteService, ServiceObservation, Snapshot } from "@/types";
import { primaryLogin } from "@/features/hosts/login-identities";

export function serviceLoginId(
  service: Pick<RemoteService, "loginByHost"> | undefined,
  host: Host | undefined,
  requested?: string | null,
) {
  if (!host) return undefined;
  const saved = service?.loginByHost?.[host.id];
  return requested ?? (typeof saved === "string" ? saved : undefined) ??
    host.defaultLoginId ?? primaryLogin(host);
}
// UI selection keys distinguish explicit host execution from a saved forward.
export const hostServiceTarget = (hostId: string) => `host:${hostId}`;
export function serviceHostId(
  service: Pick<RemoteService, "hostIds" | "ruleIds">,
  data: Pick<Snapshot, "rules">,
) {
  if (service.hostIds) return service.hostIds.length === 1 ? service.hostIds[0] : undefined;
  // Older snapshots can identify the owner solely through saved forward links.
  const owners = new Set(data.rules.filter(rule => service.ruleIds.includes(rule.id)).map(rule => rule.hostId));
  return owners.size === 1 ? owners.values().next().value : undefined;
}

export function serviceRules(service: RemoteService, data: Pick<Snapshot, "rules">) {
  const owner = serviceHostId(service, data);
  return data.rules.filter(rule => rule.hostId === owner && service.ruleIds.includes(rule.id));
}

export function serviceTarget(
  service: RemoteService,
  data: Pick<Snapshot, "rules">,
  ruleId?: string,
) {
  const hostId = serviceHostId(service, data);
  if (!hostId) return undefined;
  const hostTarget = hostServiceTarget(hostId);
  if (!ruleId || ruleId === hostTarget) return { id: hostTarget, hostId };
  if (ruleId.startsWith("host:") || !service.ruleIds.includes(ruleId)) return undefined;
  return data.rules.find(rule => rule.id === ruleId && rule.hostId === hostId);
}

export function failedCommandRetryTarget(
  data: Pick<Snapshot, "services" | "rules">,
  run: CommandRun,
) {
  if (
    run.phase !== "failed" ||
    run.finishedAt === null ||
    run.error === "authentication" ||
    run.error === "remoteUnknown" ||
    run.actionId.startsWith("$") ||
    (run.submitted && run.exitCode === null && !run.exitSignal)
  )
    return undefined;

  const service = data.services?.find(
    (item) => item.id === run.serviceId && item.revision === run.serviceRevision,
  );
  if (!service || service.executionEnabled === false) return undefined;
  const ruleId = run.workflowRuleId ?? hostServiceTarget(run.hostId);
  const target = serviceTarget(service, data, ruleId);
  const action = service.actions.find((item) => item.id === run.actionId);
  if (target?.hostId !== run.hostId || !action || action.mode === "terminal")
    return undefined;
  return { service, action, ruleId };
}

export function serviceCommandOutput(
  runs: CommandRun[],
  service: RemoteService,
  hostId: string,
) {
  if (service.hostIds && (service.hostIds.length !== 1 || service.hostIds[0] !== hostId)) return undefined;
  const local = runs.filter((run) =>
    run.serviceId === service.id &&
    run.serviceRevision === service.revision &&
    run.hostId === hostId,
  );
  return local.find((run) => run.finishedAt === null)
    ?? local.find((run) => !run.actionId.startsWith("$"));
}

export function serviceRuntimeState(
  service: RemoteService,
  hostId: string,
  loginId: string | undefined,
  runs: CommandRun[],
  observations: ServiceObservation[],
  terminalRunning: boolean,
) {
  if (service.hostIds && (service.hostIds.length !== 1 || service.hostIds[0] !== hostId)) return "unknown";
  if (terminalRunning || runs.some((run) =>
    run.hostId === hostId && run.serviceId === service.id &&
    run.serviceRevision === service.revision && run.finishedAt === null &&
    run.phase === "foreground-running" && service.actions.some((action) =>
      action.id === run.actionId && (action.kind === "start" || action.kind === "restart"),
    ),
  )) return "foreground-running";
  const fact = observations.find((item) => item.hostId === hostId && item.serviceId === service.id &&
    item.serviceRevision === service.revision && item.loginId === loginId)?.status;
  return fact && !fact.expired ? fact.value : "unknown";
}

export interface TrayServiceRequest {
  serviceId: string;
  revision: string;
  ruleId: string;
  actionId: string;
  stopTerminal: boolean;
}
export function resolveTrayServiceRequest(
  data: Pick<Snapshot, "services" | "rules">,
  request: TrayServiceRequest,
) {
  const service = data.services?.find(
    (service) =>
      service.id === request.serviceId && service.revision === request.revision,
  );
  if (!service || !serviceTarget(service, data, request.ruleId))
    return undefined;
  const action = service.actions.find(
    (action) => action.id === request.actionId,
  );
  if (
    !action ||
    (request.stopTerminal &&
      (action.kind !== "start" || action.mode !== "terminal"))
  )
    return undefined;
  return { service, action, ruleId: request.ruleId };
}
