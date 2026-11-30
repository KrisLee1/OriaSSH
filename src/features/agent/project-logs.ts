import { create } from "zustand";

export type LogCursor = { epoch: number; end: number };
export type ProjectLogUpdate = LogCursor & {
  taskId: string;
  base: number;
  start: number;
  bytes: string;
};
export type ProjectLog = LogCursor & { base: number; bytes: Uint8Array };

const useProjectLogs = create<{ logs: ReadonlyMap<string, ProjectLog> }>(
  () => ({
    logs: new Map(),
  }),
);

// A snapshot and a live event can overlap or arrive in either order. A delta
// that cannot be applied requests the retained tail through the next snapshot.
export function mergeProjectLog(
  current: ProjectLog | undefined,
  update: ProjectLogUpdate,
): ProjectLog | undefined {
  const { epoch, base, start, end } = update;
  if (
    current &&
    (epoch < current.epoch || (epoch === current.epoch && end <= current.end))
  )
    return current;

  const startsAtBase = start === base;
  if (
    !startsAtBase &&
    (!current ||
      current.epoch !== epoch ||
      current.base > base ||
      current.end < start)
  )
    return;

  const incoming = Uint8Array.from(atob(update.bytes), (byte) =>
    byte.charCodeAt(0),
  );
  if (startsAtBase || !current) return { epoch, base, end, bytes: incoming };

  const bytes = new Uint8Array(end - base);
  bytes.set(current.bytes.subarray(base - current.base));
  bytes.set(incoming.subarray(current.end - start), current.end - base);
  return { epoch, base, end, bytes };
}

export function projectLogCursors(): Record<string, LogCursor> {
  return Object.fromEntries(
    [...useProjectLogs.getState().logs].map(([id, { epoch, end }]) => [
      id,
      { epoch, end },
    ]),
  );
}

export function receiveProjectLogs(
  updates: ProjectLogUpdate[],
  tasks?: ReadonlySet<string>,
): boolean {
  const { logs } = useProjectLogs.getState();
  const next = new Map(logs);
  let changed = false;
  let complete = true;
  if (tasks) {
    for (const id of next.keys()) {
      if (!tasks.has(id)) {
        next.delete(id);
        changed = true;
      }
    }
  }
  for (const update of updates) {
    const prior = next.get(update.taskId);
    const log = mergeProjectLog(prior, update);
    if (!log) complete = false;
    else if (log !== prior) {
      next.set(update.taskId, log);
      changed = true;
    }
  }
  if (changed) useProjectLogs.setState({ logs: next });
  return complete;
}

export function useProjectLog(taskId: string) {
  return useProjectLogs((state) => state.logs.get(taskId));
}
