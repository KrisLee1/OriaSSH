import { useCallback, useEffect, useRef, useState } from "react";
import type { Terminal } from "@xterm/xterm";
import {
  commandOutput,
  completionProfile,
  editorReply,
  environmentNames,
  editorRequest,
  nativePowerShellOutput,
  nativePowerShellCommand,
  retainBlocks,
  type CommandBlock,
  type ArchivedBlock,
  type Prompt,
} from "./shell-editor";

import { captureOutput } from "./terminal-output";

function useBlockFoldState(
  blocks: CommandBlock[],
  running: CommandBlock | null,
) {
  const [folded, setFolded] = useState<ReadonlyMap<number, boolean>>(new Map());
  const toggle = useCallback(
    (key: number) => setFolded((old) => new Map(old).set(key, !old.get(key))),
    [],
  );
  const foldIfUnset = useCallback(
    (key: number) =>
      setFolded((old) => (old.has(key) ? old : new Map(old).set(key, true))),
    [],
  );
  useEffect(() => {
    const valid = new Set([...blocks.map((b) => b.id), running?.id]);
    setFolded((old) =>
      [...old.keys()].some((k) => !valid.has(k))
        ? new Map([...old].filter(([key]) => valid.has(key)))
        : old,
    );
  }, [blocks, running]);
  return [folded, toggle, foldIfUnset] as const;
}

export function useShellEditor(
  id: string,
  active: boolean,
  error: (key: string) => void,
  onCompleted?: (block: CommandBlock, native: boolean) => void,
) {
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [editing, setEditing] = useState(false);
  const [nativePrompt, setNativePrompt] = useState(false);
  const [blocks, setBlocks] = useState<ArchivedBlock[]>([]);
  const [running, setRunning] = useState<CommandBlock | null>(null);
  const [history, setHistory] = useState<string[]>([]);
  const [foldedCommands, toggleCommand] = useBlockFoldState(blocks, running);
  const [limitedOutputs, toggleOutput, autoLimitOutput] = useBlockFoldState(
    blocks,
    running,
  );
  const editorInput = useRef<HTMLTextAreaElement>(null);
  const send = useRef<((text: string) => boolean) | null>(null);
  const sequence = useRef(0);
  const nativeCommand = useRef<string | undefined>(undefined);
  const powerShellDraft = useRef<string | null>(null);
  const completedScreen = useRef<ReturnType<typeof captureOutput> | null>(null);
  const state = useRef<{
    prompt: Prompt | null;
    editing: boolean;
    block: CommandBlock | null;
  }>({ prompt: null, editing: false, block: null });
  const pending = useRef(
    new Map<
      number,
      {
        expected: string;
        resolve: (value: string[]) => void;
        reject: () => void;
      }
    >(),
  );
  const enqueue = useCallback((op: string, value: string) => {
    if (
      !state.current.editing ||
      !send.current ||
      new TextEncoder().encode(value).length > 180 * 1024
    )
      return;
    const revision = ++sequence.current;
    if (!send.current(editorRequest(op, revision, value))) return;
    const expected: Record<string, string> = {
      run: "release",
      raw: "release",
      cd: "cwd",
      list: "list",
    };
    return new Promise<string[]>((resolve, reject) => {
      pending.current.set(revision, {
        expected: expected[op] || "matches",
        resolve,
        reject,
      });
    });
  }, []);
  const query = useCallback(
    (op: string, value: string) =>
      enqueue(op, value) || Promise.reject(new Error("notRunning")),
    [enqueue],
  );
  const cancelPending = () => {
    for (const waiter of pending.current.values()) waiter.reject();
    pending.current.clear();
  };
  useEffect(() => {
    if (!active) {
      powerShellDraft.current = null;
      state.current.editing = false;
      setEditing(false);
      cancelPending();
    }
    return cancelPending;
  }, [active, id]);
  const focus = () =>
    requestAnimationFrame(() =>
      editorInput.current?.focus({ preventScroll: true }),
    );
  const receive = (data: string, term: Terminal, endRow?: number) => {
    const reply = editorReply(data, id);
    if (!reply) return true;
    const { kind, fields, revision } = reply;
    if (kind === "outputEnd" && state.current.block?.id === revision) {
      completedScreen.current = captureOutput(term);
      return true;
    }
    const native = kind === "nativePrompt" || kind === "nativePowerShell";
    const powershell = kind === "readyPowerShell" || kind === "nativePowerShell";
    if (
      fields.length >= 3 &&
      ((powershell &&
        (native || endRow !== undefined) &&
        /^(?:[^\\/:]+:[\\/]|\\\\[^\\]+\\[^\\]+)/u.test(fields[0])) ||
        ((native || kind === "ready") && fields[0].startsWith("/")))
    ) {
      cancelPending();
      const old = state.current.block;
      const { output, runs } =
        completedScreen.current ??
        captureOutput(term, true, endRow, powershell);
      completedScreen.current = null;
      const nativeLine = native && powershell
        ? nativePowerShellCommand(nativeCommand.current, powerShellDraft.current, output)
        : nativeCommand.current;
      powerShellDraft.current = null;
      if (old || output.trim()) {
        const done = old || {
          ...(state.current.prompt || { cwd: fields[0], home: fields[1] }),
          id: ++sequence.current,
          command: native && state.current.prompt ? (nativeLine ?? "") : "",
          output: "",
        };
        let body = output;
        if (powershell && native) {
          body = nativePowerShellOutput(done.command, output);
        } else if (!powershell) {
          const echo = "$ " + done.command;
          body = native && done.command && output.startsWith(echo)
            ? output.slice(echo.length).replace(/^\n/, "")
            : commandOutput(done.command, output);
        }
        const skip = output.length - body.length;
        const block = {
          ...done,
          output: body,
          runs: skip
            ? runs
                .filter((run) => run.end > skip)
                .map((run) => ({
                  ...run,
                  start: Math.max(0, run.start - skip),
                  end: run.end - skip,
                }))
            : runs,
        };
        if (block.command) onCompleted?.(block, native && !old);
        setBlocks((list) => retainBlocks(list, block));
        const admitted = native ? nativeLine : old?.command;
        if (admitted && fields[2] === "1")
          setHistory((list) =>
            [admitted, ...list.filter((item) => item !== admitted)].slice(
              0,
              500,
            ),
          );
      }
      nativeCommand.current = undefined;
      const next = {
        cwd: fields[0],
        home: fields[1],
        powershell,
        completionProfile: completionProfile(powershell, fields[7], fields[8]),
        environments: environmentNames(fields.slice(3, powershell ? 6 : 7)),
      };
      state.current = { prompt: next, editing: !native, block: null };
      setNativePrompt(native);
      setPrompt(next);
      setRunning(null);
      setEditing(!native);
    } else if (kind === "history" && revision === 0 && state.current.editing) {
      setHistory((list) =>
        [...new Set([...list, ...fields.filter(Boolean)])].slice(0, 500),
      );
    } else {
      const waiter = pending.current.get(revision);
      if (waiter && (kind === waiter.expected || kind === "error")) {
        pending.current.delete(revision);
        if (kind === "error") waiter.reject();
        else waiter.resolve(fields);
      }
    }
    return true;
  };
  const release = (value: string, raw: boolean, term: Terminal) => {
    if (!state.current.editing || !state.current.prompt) return;
    if (new TextEncoder().encode(value).length > 180 * 1024) {
      error("error.inputLimit");
      return;
    }
    const response = enqueue(raw ? "raw" : "run", value);
    if (!response) return;
    state.current.editing = false;
    const block = {
      ...state.current.prompt,
      id: sequence.current,
      command: raw ? "" : value,
      output: "",
    };
    state.current.block = block;
    setRunning(block);
    setEditing(false);
    void response.then(
      (fields) => {
        if (raw) send.current?.(value);
        else if (!(block.powershell && fields[0] === "accepted")) {
          if (value) term.paste(value);
          send.current?.("\r");
        }
        if (
          term.element?.closest('.terminal-session-panel[data-active="true"]')
        )
          term.focus();
      },
      () => {},
    );
  };
  const changed = useCallback((cwd: string) => {
    if (
      state.current.prompt &&
      cwd &&
      (state.current.prompt.powershell || cwd.startsWith("/"))
    ) {
      const next = { ...state.current.prompt, cwd };
      state.current.prompt = next;
      setPrompt(next);
    }
  }, []);
  return {
    prompt,
    nativePrompt,
    nativeCommand,
    powerShellDraft,
    editing,
    blocks,
    running,
    history,
    foldedCommands,
    limitedOutputs,
    editorInput,
    send,
    query,
    receive,
    release,
    changed,
    toggleCommand,
    toggleOutput,
    autoLimitOutput,
    focus,
    atPrompt: () => state.current.editing,
    foreground: () => !!state.current.block?.command.trim(),
    clear: () => setBlocks([]),
  };
}
