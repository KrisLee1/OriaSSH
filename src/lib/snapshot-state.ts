import type { Runtime, RuntimeMetrics, Snapshot } from "@/types";
import { equalJsonValue } from "./json-equal";

function shareItems<T>(
  before: T[] | undefined,
  next: T[],
  key: keyof T,
  reconcile = (_: T, item: T) => item,
): T[] {
  if (!before) return next;
  const saved = new Map(before.map((item) => [item[key], item]));
  const items = next.map((item) => {
    const previous = saved.get(item[key]);
    if (!previous) return item;
    const current = reconcile(previous, item);
    return equalJsonValue(previous, current) ? previous : current;
  });
  return items.length === before.length &&
    items.every((item, index) => item === before[index])
    ? before
    : items;
}

function mergeRuntimeMetrics(runtime: Runtime, metrics: Runtime | RuntimeMetrics): Runtime {
  if (runtime.runId !== metrics.runId ||
      (metrics.metricsRevision ?? 0) <= (runtime.metricsRevision ?? 0)) {
    return runtime;
  }
  return {
    ...runtime,
    sent: metrics.sent,
    received: metrics.received,
    uptimeSecs: metrics.uptimeSecs,
    sentPerSecond: metrics.sentPerSecond,
    receivedPerSecond: metrics.receivedPerSecond,
    history: metrics.history,
    metricsRevision: metrics.metricsRevision,
  };
}

export function mergeMetrics(before: Snapshot, batch: RuntimeMetrics[]): Snapshot {
  const byRun = new Map(batch.map((metrics) => [metrics.runId, metrics]));
  let changed = false;
  const runtimes = before.runtimes.map((runtime) => {
    const metrics = byRun.get(runtime.runId);
    if (!metrics || metrics.ruleId !== runtime.ruleId || runtime.status !== "listening")
      return runtime;
    const next = mergeRuntimeMetrics(runtime, metrics);
    changed ||= next !== runtime;
    return next;
  });
  return changed ? { ...before, runtimes } : before;
}

// Native snapshots remain authoritative. Reuse equal values so a metrics tick
// does not invalidate every saved host, rule, service and unaffected runtime.
export function mergeSnapshot(before: Snapshot, next: Snapshot): Snapshot {
  if (next.revision < before.revision) return before;
  const same = <T>(previous: T, value: T) =>
    equalJsonValue(previous, value) ? previous : value;
  return {
    ...next,
    hosts: shareItems(before.hosts, next.hosts, "id"),
    loginCredentials: next.loginCredentials && shareItems(before.loginCredentials, next.loginCredentials, "id"),
    rules: shareItems(before.rules, next.rules, "id"),
    services: next.services && shareItems(before.services, next.services, "id"),
    runtimes: shareItems(before.runtimes, next.runtimes, "ruleId", (previous, item) =>
      mergeRuntimeMetrics(item, previous)),
    addedHostIds: same(before.addedHostIds, next.addedHostIds),
    diagnostics: same(before.diagnostics, next.diagnostics),
    sourceFiles: same(before.sourceFiles, next.sourceFiles),
    activity: same(before.activity, next.activity),
  };
}
