import { useTerminalAgents } from "@/features/agent/access";
import { invoke } from "@tauri-apps/api/core";
import { CommandHistory } from "./archived-command";
import { isPowerShellRepaintRow, visiblePromptLine } from "./visible-prompt-line";
import { CommandHeader, CommandEditor } from "./command-editor";
import { PaneIdentity } from "./pane-identity";
import {
  captureOutput,
  powerShellOutputEnd,
  powerShellOutputStart,
  selectOutputMatch,
  terminalTextRange,
  selectionFragments,
} from "./terminal-output";
import {
  commandOutput,
  exceedsPreviewHeight,
  matchesCommandEcho,
  promptSymbol,
} from "./shell-editor";
import { SudoPrompt } from "./sudo-prompt";
import { clearObservedCommand, showObservedCommand, submittedPromptLine } from "./observed-command";
import { useShellEditor } from "./use-shell-editor";
import "./shell-editor.css";
import { SearchInput } from "@/components/ui/search-input";
import {
  Fragment,
  useCallback,
  useMemo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
} from "react";
import { AnimatePresence } from "motion/react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import "@xterm/xterm/css/xterm.css";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Modal, ModalActions } from "@/components/tunnel-form";
import {
  ContextMenu,
  ContextMenuTrigger,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuShortcut,
} from "@/components/ui/context-menu";
import {
  CopyIcon,
  ClipboardPasteIcon,
  SearchIcon,
  BroomSparklesIcon,
  ArrowDownIcon,
  ArrowUpIcon,
  XIcon,
} from "lucide-react";
import * as bridge from "@/lib/bridge";
import type { TerminalFrame, TerminalSession } from "@/types";
import {
  displayPaste,
  needsPasteReview,
  terminalShortcutAction,
  type TerminalTabControls,
} from "./terminal-model";

function solidColor(value: string, fallback: string) {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d");
  if (!ctx) return fallback;
  ctx.fillStyle = fallback;
  ctx.fillRect(0, 0, 1, 1);
  ctx.fillStyle = value;
  ctx.fillRect(0, 0, 1, 1);
  return (
    "#" +
    [...ctx.getImageData(0, 0, 1, 1).data]
      .slice(0, 3)
      .map((n) => n.toString(16).padStart(2, "0"))
      .join("")
  );
}
export default function TerminalView({
  session,
  clientId,
  controls,
  identity,
  active,
  visible,
  onError,
  busy = false,
}: {
  session: TerminalSession;
  clientId: string;
  controls: Map<string, TerminalTabControls>;
  identity: Omit<ComponentProps<typeof PaneIdentity>, "session" | "agentActions">;
  busy?: boolean;
  active: boolean;
  visible: boolean;
  onError: (error: string) => void;
}) {
  const { t } = useTranslation("terminal");
  const container = useRef<HTMLDivElement>(null),
    terminalHost = useRef<HTMLDivElement>(null),
    terminal = useRef<Terminal | null>(null),
    search = useRef<SearchAddon | null>(null);
  const turn = session.desktopInputTurn;
  const readOnly = Boolean(session.agentName && !turn);
  const agentDraft = !turn && session.phase === "running" ? session.agentDraft : undefined;
  const canEdit = !readOnly || !!agentDraft;
  const [editedDraft, setEditedDraft] = useState<{ id: string; line: string }>();
  const [switching, setSwitching] = useState(false);
  const switchingRef = useRef(false);
  const pendingInput = useRef(Promise.resolve());
  async function changeAgentInput(stop: boolean) {
    if (switchingRef.current || (!stop && (!turn || !session.inputFinish))) return;
    switchingRef.current = true;
    setSwitching(true);
    try {
      await pendingInput.current;
      if (stop) await bridge.takeOverAgentTerminal(session.id, clientId);
      else if (turn) await bridge.cancelAgentTerminalInput(session.id, turn);
    } catch (error) {
      onError(String(error));
    } finally {
      switchingRef.current = false;
      setSwitching(false);
    }
  }
  async function actOnDraft(command: string | null) {
    if (!agentDraft || switchingRef.current) return;
    switchingRef.current = true;
    setSwitching(true);
    if (command !== null) nativeSubmitted.current = true;
    if (shell.nativePrompt && shell.prompt?.powershell) shell.powerShellDraft.current = command;
    try {
      await bridge.agentTerminalDraft(session.id, clientId, agentDraft.id, command,
        terminal.current?.modes.bracketedPasteMode ?? false);
      setEditedDraft((edited) => edited?.id === agentDraft.id ? undefined : edited);
    } catch (error) {
      if (command !== null) {
        nativeSubmitted.current = false;
        shell.powerShellDraft.current = null;
      }
      onError(String(error));
    } finally {
      switchingRef.current = false;
      setSwitching(false);
    }
  }
  const agents = useTerminalAgents();
  const nativeSubmitted = useRef(false);
  const historyWrites = useRef(Promise.resolve());
  const sudoFeedback = useRef<((text: string) => void) | null>(null);
  const shell = useShellEditor(
    session.id,
    session.finishedAt === null,
    onError,
    ({command, cwd, output}, native) => {
      const submitted = nativeSubmitted.current;
      nativeSubmitted.current = false;
      if (current.current.session.inputFinish || (native && !current.current.session.agentName && !submitted)) return;
      if (new TextEncoder().encode(command).length > 16384) return;
      const excerpt = output.slice(-32768);
      historyWrites.current = historyWrites.current.then(() => invoke<void>("record_terminal_command", { id: session.id, clientId, command, cwd, output: excerpt,
        truncated: excerpt.length !== output.length || output.split("\n").length >= 5000,
      })).catch(e => onError(String(e)));
    },
  );
  const rawCommand = useRef({ markedPrompt: false, running: false });
  const shellRef = useRef(shell);
  shellRef.current = shell;
  const stagedCommand = agentDraft?.command;
  useEffect(() => {
    // The CLI can submit the visible draft after approval without a desktop
    // key event. The next prompt verifies its echo before archiving the block.
    if (turn || !session.agentName) shell.powerShellDraft.current = null;
    else if (stagedCommand && shell.nativePrompt && shell.prompt?.powershell)
      shell.powerShellDraft.current = stagedCommand;
  }, [stagedCommand, agentDraft?.id, shell.nativePrompt, shell.prompt?.powershell, shell.powerShellDraft, turn, session.agentName]);
  useEffect(() => {
    // An integrated prompt can log out cleanly and let the remote shell save its history.
    // A foreground program or plain PTY is disconnected directly by the workspace.
    const logout = async () => {
      if (!shellRef.current.editing) return;
      let timeout: ReturnType<typeof setTimeout> | undefined;
      try {
        await Promise.race([
          shellRef.current.query("logout", "").catch(() => {}),
          new Promise<void>((resolve) => {
            timeout = setTimeout(resolve, 1200);
          }),
        ]);
      } finally {
        clearTimeout(timeout);
      }
    };
    if (readOnly) return;
    controls.set(session.id, {
      logout,
      atPrompt: () => shellRef.current.atPrompt(),
      foreground: () =>
        shellRef.current.foreground() ||
        (!shellRef.current.atPrompt() && rawCommand.current.running) ||
        terminal.current?.buffer.active.type === "alternate",
    });
    return () => {
      controls.delete(session.id);
    };
  }, [controls, session.id, readOnly]);
  const transcript = useRef<HTMLDivElement>(null);
  const readingFoldedCommand = useRef<number | null>(null);
  const focusInput = useCallback(() => {
    const field = shellRef.current.editorInput.current;
    if (field && !field.readOnly) shellRef.current.focus();
    else terminal.current?.focus();
  }, []);
  const menuSelection = useRef("");
  const menuRange = useRef<Range | null>(null);
  const selectedText = () => {
    const selection = window.getSelection();
    if (
      selection?.anchorNode &&
      transcript.current?.contains(selection.anchorNode) &&
      !selection.isCollapsed
    )
      return selection.toString();
    const input = shell.editorInput.current;
    return (
      (input &&
        input === document.activeElement &&
        input.value.slice(input.selectionStart, input.selectionEnd)) ||
      terminal.current?.getSelection() ||
      ""
    );
  };
  const selectedRange = () => {
    const input = shellRef.current.editorInput.current;
    const mirror = input?.parentElement?.querySelector(".shell-mirror");
    if (
      input &&
      mirror &&
      input === document.activeElement &&
      input.selectionStart !== input.selectionEnd
    )
      return (
        terminalTextRange(mirror, input.selectionStart, input.selectionEnd) ??
        null
      );
    const selection = window.getSelection();
    if (
      !selection?.rangeCount ||
      selection.isCollapsed ||
      !transcript.current?.contains(selection.anchorNode) ||
      !selection.anchorNode?.parentElement?.closest("pre")
    )
      return null;
    return selection.getRangeAt(0).cloneRange();
  };
  const rememberSelection = () => {
    menuSelection.current = selectedText();
    menuRange.current = selectedRange();
    setCanCopy(!!menuSelection.current);
  };
  const clearScreen = () => {
    shellRef.current.clear();
    if (!readOnly) historyWrites.current = historyWrites.current.then(() => invoke<void>("clear_terminal_commands", {id: session.id, clientId})).catch(e => onError(String(e)));
    terminal.current?.clear();
  };
  const pasteText = (value: string) => {
    if (!canEdit) return;
    const input = shellRef.current.editorInput.current;
    if (!input) {
      terminal.current?.paste(value);
      return;
    }
    input.focus();
    // insertText dispatches the native input event, preserving textarea undo and selection.
    document.execCommand("insertText", false, value);
  };
  const current = useRef({ session, onError, t, visible });
  current.current = { session, onError, t, visible };
  const requestFit = useRef<() => void>(null);
  const [query, setQuery] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
  const lastMatch = useRef({ query: "", index: -1 });
  const findMatch = (backward: boolean) => {
    if (!query) return;
    const found = backward
      ? search.current?.findPrevious(query)
      : search.current?.findNext(query);
    if (found) return;
    const matches: { id: number; part: string; offset: number }[] = [];
    const needle = query.toLocaleLowerCase();
    for (const block of shell.blocks) {
      for (const [part, value] of [
        ["shell-command", block.command && promptSymbol(block.powershell) + " " + block.command],
        ["shell-output-text", block.output],
      ]) {
        const text = value.toLocaleLowerCase();
        for (
          let at = text.indexOf(needle);
          at >= 0;
          at = text.indexOf(needle, at + needle.length)
        )
          matches.push({ id: block.id, part, offset: at });
      }
    }
    if (!matches.length) return;
    const previous =
      lastMatch.current.query === query
        ? lastMatch.current.index
        : backward
          ? 0
          : -1;
    const index =
      (previous + (backward ? -1 : 1) + matches.length) % matches.length;
    lastMatch.current = { query, index };
    const match = matches[index];
    if (shell.foldedCommands.get(match.id)) shell.toggleCommand(match.id);
    if (
      match.part === "shell-output-text" &&
      shell.limitedOutputs.get(match.id)
    )
      shell.toggleOutput(match.id);
    requestAnimationFrame(() => {
      const el = transcript.current?.querySelector(
        `[data-command-block="${match.id}"] .${match.part}`,
      );
      if (el) selectOutputMatch(el, match.offset, match.offset + query.length);
    });
  };
  const pasteTarget = canEdit && visible && session.phase === "running"
    ? turn ?? agentDraft?.id ?? session.id
    : null;
  const currentPasteTarget = useRef(pasteTarget);
  currentPasteTarget.current = pasteTarget;
  const [paste, setPaste] = useState<{ kind: "manual" } | { kind: "review"; text: string } | null>(null);
  const manualPasteInput = useRef<HTMLTextAreaElement>(null);
  const pendingPasteAfterClose = useRef<{ text: string; target: string } | null>(null);
  useEffect(() => setPaste(null), [pasteTarget]);
  const [showSearch, setShowSearch] = useState(false);
  const [fullScreen, setFullScreen] = useState(false);
  const latestCommand = useMemo(() => {
    if (shell.running?.command.trim()) return shell.running.id;
    for (let i = shell.blocks.length - 1; i >= 0; i--) {
      if (shell.blocks[i].command.trim()) return shell.blocks[i].id;
    }
  }, [shell.blocks, shell.running]);
  const liveCommandFolded =
    !!shell.running && shell.foldedCommands.get(shell.running.id);
  const [echoedLine, setEchoedLine] = useState<string | null>(null);
  const showObservedInput = shell.nativePrompt && echoedLine !== null && !fullScreen &&
    session.finishedAt === null && (readOnly || (session.inputFinish !== "key" && echoedLine === ""));
  const nativeInput = useRef<((line: string, action: "run" | "raw" | "complete") => void) | null>(null);
  const screenHidden = showObservedInput || shell.editing || (liveCommandFolded && !fullScreen);
  const liveCommand =
    !fullScreen && !liveCommandFolded && shell.running?.command
      ? shell.running
      : null;
  const liveFolded =
    !!liveCommand && !!shell.limitedOutputs.get(liveCommand.id);
  // Offsets belong to a command, including when its live grid becomes archived text.
  const previewPositions = useRef(new Map<number, number>());
  useEffect(() => {
    const retained = new Set(shell.blocks.map(block => block.id));
    if (shell.running) retained.add(shell.running.id);
    for (const id of previewPositions.current.keys())
      if (!retained.has(id)) previewPositions.current.delete(id);
  }, [shell.blocks, shell.running]);
  const [ready, setReady] = useState(false);
  useLayoutEffect(() => {
    // The integrated editor and transcript expose their own accessible text.
    // xterm measures every accessible row on resize, even under visibility:hidden.
    if (terminal.current)
      terminal.current.options.screenReaderMode = visible && !screenHidden;
  }, [ready, visible, screenHidden]);
  useLayoutEffect(() => {
    const term = terminal.current,
      screen = container.current,
      pane = transcript.current;
    const output = screen?.parentElement,
      viewport = output?.parentElement,
      header = viewport?.previousElementSibling;
    if (
      !liveCommand ||
      !ready ||
      !term ||
      !screen ||
      !pane ||
      !output ||
      !viewport ||
      !header
    )
      return;
    const grid = screen.querySelector<HTMLElement>(".xterm-screen");
    const scroller = liveFolded ? viewport : pane;
    const positions = previewPositions.current;
    let initialPosition = liveFolded ? positions.get(liveCommand.id) ?? 0 : undefined;
    const commandLines = liveCommand.command.split("\n");
    let frame = 0;
    // Move the PTY grid through the retained rows without resizing the remote terminal.
    const sync = () => {
      const buf = term.buffer.active;
      if (buf.type !== "normal" || !grid?.offsetHeight) return;
      const cell = grid.offsetHeight / term.rows;
      let echoRows = 0;
      if (liveCommand.powershell) {
        echoRows = powerShellOutputStart(term);
      } else {
        let logicalLine = "";
        let index = 0;
        for (let row = 0; row < buf.length && index < commandLines.length; row++) {
          const line = buf.getLine(row);
          if (!line) break;
          const wraps = buf.getLine(row + 1)?.isWrapped;
          logicalLine += line.translateToString(!wraps);
          if (row === 0 && !logicalLine.startsWith("$")) break;
          if (wraps) continue;
          if (!matchesCommandEcho(logicalLine, commandLines[index], index === 0))
            break;
          echoRows = row + 1;
          logicalLine = "";
          index++;
        }
      }
      const oldTop = scroller.scrollTop;
      const atEnd =
        scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop < 2;
      let visibleRows = term.rows;
      // Include the active cursor in a live preview, but exclude empty PTY rows below it.
      if (buf.baseY === 0 || liveFolded) {
        while (
          visibleRows > buf.cursorY + 1 &&
          !buf.getLine(buf.baseY + visibleRows - 1)?.translateToString(true)
        )
          visibleRows--;
      }
      const gridInset =
        grid.getBoundingClientRect().top - screen.getBoundingClientRect().top;
      const gridHeight =
        screen.offsetHeight - gridInset + (buf.baseY - echoRows) * cell;
      // Empty rows below the cursor must not push a short result under its sticky header.
      const height = Math.max(
        0,
        gridHeight - (term.rows - visibleRows) * cell,
      );
      viewport.toggleAttribute(
        "data-long-output",
        exceedsPreviewHeight(
          height,
          pane.clientHeight,
          parseFloat(getComputedStyle(header).lineHeight),
        ),
      );
      const resized = output.style.height !== height + "px";
      if (resized) output.style.height = height + "px";
      if (resized || initialPosition !== undefined) {
        scroller.scrollTop = initialPosition ?? (atEnd ? scroller.scrollHeight : oldTop);
        initialPosition = undefined;
      }
      screen.style.top = (liveFolded ? 0 : header.clientHeight) + "px";
      const outputTop = output.getBoundingClientRect().top;
      const covered =
        (liveFolded
          ? viewport.getBoundingClientRect().top
          : pane.getBoundingClientRect().top + header.clientHeight) - outputTop;
      const row = Math.max(
        0,
        Math.min(buf.baseY, echoRows + Math.floor(covered / cell)),
      );
      if (buf.viewportY !== row) term.scrollToLine(row);
      // Sticky keeps painted PTY cells on screen during native scroll jumps.
      // Only compensate for the fractional row and the echoed command.
      const stickyOffset = Math.max(
        0,
        Math.min(covered, height - screen.offsetHeight),
      );
      screen.style.transform = `translateY(${(row - echoRows) * cell - stickyOffset - gridInset}px)`;
    };
    const schedule = () => {
      if (!frame)
        frame = requestAnimationFrame(() => {
          frame = 0;
          sync();
        });
    };
    // Let the wheel's native default action scroll the transcript before xterm's
    // wheel handler can consume it. The alternate screen keeps native input.
    const wheel = (event: WheelEvent) => event.stopPropagation();
    output.addEventListener("wheel", wheel, { capture: true, passive: true });
    const onScroll = () => {
      if (liveFolded && viewport.clientHeight && viewport.scrollHeight > viewport.clientHeight)
        positions.set(liveCommand.id, viewport.scrollTop);
      sync();
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    const watchers = [term.onWriteParsed(schedule), term.onResize(schedule)];
    const observer = new ResizeObserver(schedule);
    observer.observe(header);
    observer.observe(screen);
    sync();
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      watchers.forEach((w) => w.dispose());
      scroller.removeEventListener("scroll", onScroll);
      output.removeEventListener("wheel", wheel, true);
      viewport.removeAttribute("data-long-output");
      output.style.height = "";
      screen.style.transform = "";
      screen.style.top = "";
      if (term.buffer.active.type === "normal") term.scrollToBottom();
    };
  }, [liveCommand, liveFolded, ready]);
  useLayoutEffect(() => {
    const pane = transcript.current;
    const surface = pane?.querySelector(".shell-surface");
    if (!visible || fullScreen || !pane || !surface) return;
    let clipped: HTMLElement | null = null;
    const sync = () => {
      // Only the block crossing the top edge can have output behind its header.
      const top = pane.getBoundingClientRect().top;
      const blocks = surface.children;
      let low = 0,
        high = blocks.length;
      while (low < high) {
        const mid = Math.floor((low + high) / 2);
        if (blocks[mid].getBoundingClientRect().bottom <= top) low = mid + 1;
        else high = mid;
      }
      const header = blocks[low]?.firstElementChild;
      const output = header?.nextElementSibling as HTMLElement | null;
      const overlap =
        header && output
          ? header.getBoundingClientRect().bottom -
            output.getBoundingClientRect().top
          : 0;
      if (clipped && (clipped !== output || overlap <= 0))
        clipped.style.removeProperty("clip-path");
      clipped = overlap > 0 && output ? output : null;
      if (clipped && header) {
        // Mask only the strip occupied by the sticky header. A stale inset
        // would hide the entire destination of a fast upward thumb jump.
        const from = Math.max(0, overlap - header.clientHeight);
        clipped.style.clipPath = `polygon(0 0,100% 0,100% ${from}px,0 ${from}px,0 ${overlap}px,100% ${overlap}px,100% 100%,0 100%)`;
      }
    };
    sync();
    const observer = new ResizeObserver(sync);
    observer.observe(surface);
    observer.observe(pane);
    pane.addEventListener("scroll", sync, { passive: true });
    return () => {
      observer.disconnect();
      pane.removeEventListener("scroll", sync);
      clipped?.style.removeProperty("clip-path");
    };
  }, [
    visible,
    fullScreen,
    shell.blocks,
    shell.limitedOutputs,
    shell.foldedCommands,
    liveCommand,
  ]);
  const [menuOpen, setMenuOpen] = useState(false);
  const [canCopy, setCanCopy] = useState(false);
  const [highlights, setHighlights] = useState<
    ReturnType<typeof selectionFragments>
  >([]);
  useLayoutEffect(() => {
    const pane = transcript.current;
    if (!visible || !pane) return;
    if (!menuOpen) {
      menuSelection.current = "";
      menuRange.current = null;
    }
    // Paint the same range before and during the menu. Inactive native selection
    // in WebKit otherwise changes its foreground, background and line-break geometry.
    const registry =
      typeof Highlight !== "undefined" ? CSS.highlights : undefined;
    const name = "oria-terminal-selection";
    const highlight = registry && (registry.get(name) ?? new Highlight());
    if (highlight) registry?.set(name, highlight);
    let previous: Range | null = null;
    let frame = 0;
    const measure = () => {
      if (previous) highlight?.delete(previous);
      previous = menuOpen ? menuRange.current : selectedRange();
      if (previous && previous.commonAncestorContainer.isConnected) {
        highlight?.add(previous);
        setHighlights(selectionFragments(previous, pane));
      } else setHighlights((old) => (old.length ? [] : old));
    };
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    };
    measure();
    const observer = new ResizeObserver(schedule);
    observer.observe(pane);
    if (pane.firstElementChild) observer.observe(pane.firstElementChild);
    document.addEventListener("selectionchange", schedule);
    pane.addEventListener("select", schedule, true);
    pane.addEventListener("scroll", schedule, true);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      pane.removeEventListener("scroll", schedule, true);
      pane.removeEventListener("select", schedule, true);
      document.removeEventListener("selectionchange", schedule);
      if (previous) highlight?.delete(previous);
      if (highlight?.size === 0) registry?.delete(name);
    };
  }, [menuOpen, visible]);
  const [keyboardAnchor, setKeyboardAnchor] = useState<{
    x: number;
    y: number;
  } | null>(null);
  const mac =
    typeof navigator !== "undefined" &&
    /Mac|iPhone|iPad/.test(navigator.platform);
  const windows = typeof navigator !== "undefined" && navigator.platform.startsWith("Win");
  const openSearch = () => {
    setShowSearch(true);
    requestAnimationFrame(() => searchInput.current?.focus());
  };
  const openContextMenu = () => {
    const rect =
      shellRef.current.editorInput.current?.getBoundingClientRect() ||
      terminal.current?.textarea?.getBoundingClientRect() ||
      container.current?.getBoundingClientRect();
    if (!rect) return;
    setKeyboardAnchor({ x: rect.left, y: rect.bottom });
    rememberSelection();
    setMenuOpen(true);
  };
  const copy = async (selected = selectedText()) => {
    if (!selected) return;
    try {
      await navigator.clipboard.writeText(selected);
    } catch {
      // The menu owns focus, so the native copy event needs the saved terminal selection.
      let handled = false;
      const writeSelection = (event: ClipboardEvent) => {
        if (!event.clipboardData) return;
        event.clipboardData.setData("text/plain", selected);
        event.preventDefault();
        event.stopImmediatePropagation();
        handled = true;
      };
      document.addEventListener("copy", writeSelection, true);
      try {
        if (!document.execCommand("copy") || !handled)
          onError("clipboardFallback");
      } catch {
        onError("clipboardFallback");
      } finally {
        document.removeEventListener("copy", writeSelection, true);
      }
    }
  };
  const pasteAfterDialog = (text: string) => {
    if (!pasteTarget) return;
    pendingPasteAfterClose.current = { text, target: pasteTarget };
    setPaste(null);
  };
  const reviewPaste = (text: string, fromDialog = false) => {
    if (!pasteTarget || !text) return;
    if (new TextEncoder().encode(text).length > 256 * 1024) {
      onError("error.inputLimit");
      return;
    }
    if (needsPasteReview(text)) setPaste({ kind: "review", text });
    else if (fromDialog) pasteAfterDialog(text);
    else pasteText(text);
  };
  const pasteClipboard = async () => {
    if (!pasteTarget) return;
    try {
      const text = await navigator.clipboard.readText();
      if (currentPasteTarget.current === pasteTarget) reviewPaste(text);
    } catch {
      if (currentPasteTarget.current === pasteTarget) setPaste({ kind: "manual" });
    }
  };
  const copyBlock = useCallback(
    (value: string) => callbacks.current.copy(value),
    [],
  );
  const callbacks = useRef({
    copy,
    reviewPaste,
    pasteClipboard,
    openSearch,
    openContextMenu,
  });
  callbacks.current = {
    copy,
    reviewPaste,
    pasteClipboard,
    openSearch,
    openContextMenu,
  };
  useEffect(() => {
    if (!visible) setMenuOpen(false);
    else requestFit.current?.();
  }, [visible]);
  useEffect(() => {
    const element = terminalHost.current;
    if (!element) return;
    let disposed = false;
    let cleanup: (() => void) | undefined;
    queueMicrotask(() => {
      if (disposed) return;
      let pendingBytes = 0,
        inputSequence = 0,
        lastFrame: number | undefined,
        failedInput = false;
      let queue = Promise.resolve();
      let failedTurn: string | undefined;
      const reduced = matchMedia("(prefers-reduced-motion: reduce)");
      Terminal.strings.promptLabel = current.current.t("input");
      Terminal.strings.tooMuchOutput = current.current.t(
        "screenReaderOutputLimit",
      );
      const term = new Terminal({
        cols: session.cols,
        rows: session.rows,
        scrollback: 5000,
        disableStdin: Boolean(current.current.session.agentName && !current.current.session.desktopInputTurn),
        rightClickSelectsWord: false,
        fontSize: 13,
        fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
        cursorBlink: !reduced.matches,
        screenReaderMode: true,
        allowProposedApi: false,
        allowTransparency: true,
        linkHandler: {
          activate: (_event, url) => {
            if (/^https?:\/\//i.test(url))
              void bridge
                .openExternalUrl(url)
                .catch(() => current.current.onError("error.linkFailed"));
          },
        },
      });
      const fit = new FitAddon(),
        finder = new SearchAddon();
      term.loadAddon(fit);
      term.loadAddon(finder);
      const clipboardGuard = term.parser.registerOscHandler(52, () => true);
      term.open(element);
      term.textarea?.setAttribute(
        "aria-label",
        `${current.current.t("input")} ${session.endpoint}`,
      );
      terminal.current = term;
      search.current = finder;
      setReady(true);
      let submittedTurn: string | null | undefined;
      const send = (bytes: Uint8Array, submit = false) => {
        const inputTurn = current.current.session.desktopInputTurn;
        if (
          disposed ||
          (current.current.session.agentName && (!inputTurn || inputTurn === failedTurn || inputTurn === submittedTurn || switchingRef.current)) || failedInput ||
          current.current.session.finishedAt !== null
        )
          return false;
        if (pendingBytes + bytes.length > 256 * 1024) {
          current.current.onError("error.inputLimit");
          return false;
        }
        if (submit) submittedTurn = inputTurn;
        pendingBytes += bytes.length;
        for (let start = 0; start < bytes.length; start += 4096) {
          const part = [...bytes.slice(start, start + 4096)];
          queue = queue
            .then(async () => {
              if (disposed || failedInput || (inputTurn && inputTurn === failedTurn)) return;
              const sequence = inputSequence + 1;
              try {
                if (inputTurn) {
                  await bridge.agentTerminalDesktopInput(session.id, inputTurn, part, submit);
                  return;
                }
                await bridge.terminalInput(
                  session.id,
                  clientId,
                  sequence,
                  part,
                );
                inputSequence = sequence;
              } catch (error) {
                if (String(error) === "takeoverRequired") return;
                current.current.onError("error.inputFailed");
                if (inputTurn) {
                  failedTurn = inputTurn;
                  return;
                }
                failedInput = true;
                void bridge.closeTerminal(session.id, clientId).catch(() => {});
              }
            })
            .finally(() => {
              pendingBytes -= part.length;
            });
        }
        pendingInput.current = queue;
        return true;
      };
      shellRef.current.send.current = (text) =>
        send(new TextEncoder().encode(text));
      let windowsPrompt:
        | { data: string; revision: string; marker: string }
        | undefined;
      let powerShellEditor = false;
      let windowsStartup = true;
      const finishWindowsOutput = () => {
        if (!windowsPrompt) return;
        const { data, revision, marker } = windowsPrompt;
        const row = powerShellOutputEnd(term, marker);
        if (row === undefined) return;
        windowsPrompt = undefined;
        shellRef.current.receive(data, term, row);
        rawCommand.current.running = false;
        send(new TextEncoder().encode(`#oria ack ${revision} \n`));
      };
      let nativeSymbol: string | undefined;
      let paintingPowerShellPrompt = false;
      let nativePowerShellPrompt: { data: string; clearScrollback: boolean } | undefined;
      let nativeDraftSent = false;
      const startNativePrompt = (powershell: boolean) => {
        paintingPowerShellPrompt = powershell;
        nativeSymbol = promptSymbol(powershell);
        nativeDraftSent = false;
        clearObservedCommand(session.id);
      };
      const releaseObservedLine = () => {
        nativeSymbol = undefined;
        paintingPowerShellPrompt = false;
        setEchoedLine(null);
      };
      const clearObserved = () => clearObservedCommand(session.id);
      const nativeFeed = term.onLineFeed(() => {
        if (nativeSymbol) {
          const command = submittedPromptLine(term, nativeSymbol);
          // ConPTY repaints the cleared screen using line feeds after the OSC
          // prompt marker. Wait for the input row to appear before yielding it.
          const buffer = term.buffer.active;
          if (nativeSymbol === ">" && !command && (
            paintingPowerShellPrompt ||
            isPowerShellRepaintRow(buffer.getLine(buffer.baseY + buffer.cursorY - 1))
          )) return;
          shellRef.current.nativeCommand.current = command;
          const currentSession = current.current.session;
          if (command && currentSession.agentName && !currentSession.desktopInputTurn) showObservedCommand({ session: session.id, host: session.hostId, name: currentSession.agentName, command });
        }
        releaseObservedLine();
      });
      const nativeDisplay = term.onWriteParsed(() => {
        const line = nativeSymbol && !nativeDraftSent ? visiblePromptLine(term, nativeSymbol) : null;
        if (line !== null) paintingPowerShellPrompt = false;
        setEchoedLine(line);
      });
      nativeInput.current = (line, action) => {
        if (!nativeSymbol || visiblePromptLine(term, nativeSymbol) !== "" ||
          current.current.session.inputFinish === "key" || (current.current.session.agentName && !current.current.session.desktopInputTurn)) return;
        if (nativeDraftSent) return;
        nativeDraftSent = true;
        setEchoedLine(null);
        if (action === "run") nativeSubmitted.current = true;
        if (action === "raw") {
          send(new TextEncoder().encode(line));
        } else if (action === "complete" && !/[\x00-\x1f\x7f]/.test(line)) {
          // Deliver the line and Tab as one edit to the remote readline.
          send(new TextEncoder().encode(line + "\t"));
        } else {
          if (line) term.paste(line);
          send(new Uint8Array([action === "run" ? 13 : 9]), action === "run" && current.current.session.inputFinish === "enter");
        }
        term.focus();
      };
      const receiveShellMessage = (data: string) => {
        const editor = shellRef.current;
        const handled = editor.receive(data, term);
        if (editor.atPrompt()) rawCommand.current.running = false;
        return handled;
      };
      const powerShellErase = term.parser.registerCsiHandler({ final: "J" }, ([mode]) => {
        if (!nativePowerShellPrompt) return false;
        // ConPTY can forward the OSC and the scrollback clear before its final
        // output cells. Archive immediately before the viewport is erased.
        if (mode === 3) {
          nativePowerShellPrompt.clearScrollback = true;
          return true;
        }
        if (mode !== 2) return false;
        const { data, clearScrollback } = nativePowerShellPrompt;
        nativePowerShellPrompt = undefined;
        receiveShellMessage(data);
        if (clearScrollback) term.clear();
        startNativePrompt(true);
        return false;
      });
      const shellMessages = term.parser.registerOscHandler(6973, (data) => {
        if (data.startsWith(session.id + ";nativePrompt;")) startNativePrompt(false);
        if (current.current.session.serviceId) return false;
        if (data.startsWith(session.id + ";nativePowerShell;")) {
          nativePowerShellPrompt = { data, clearScrollback: false };
          return true;
        }
        if (
          powerShellEditor && windowsStartup &&
          data === session.id + ";initPowerShell;0;"
        ) {
          windowsStartup = false;
          send(new Uint8Array([13]));
          return true;
        }
        if (powerShellEditor && data.startsWith(session.id + ";readyPowerShell;")) {
          windowsStartup = false;
          const revision = data.split(";", 3)[2];
          if (/^\d+$/.test(revision)) {
            windowsPrompt = {
              data,
              revision,
              marker: `oria-${session.id.slice(-12)}-${revision}`,
            };
          }
          return true;
        }
        return receiveShellMessage(data);
      });
      const markCommand = (payload: string) => {
        const marker = payload.split(";", 1)[0];
        if (marker === "A" || marker === "D") {
          rawCommand.current = { markedPrompt: true, running: false };
        } else if (marker === "C") {
          rawCommand.current.running = true;
        }
        return true;
      };
      const commandMarkers = term.parser.registerOscHandler(133, markCommand);
      const vscodeMarkers = term.parser.registerOscHandler(633, markCommand);
      const alternate = term.buffer.onBufferChange((buffer) => {
        setFullScreen(buffer.type === "alternate");
        if (buffer.type === "alternate") releaseObservedLine();
        const view = shellRef.current;
        if (
          buffer.type === "alternate" &&
          view.running &&
          view.foldedCommands.get(view.running.id)
        )
          view.toggleCommand(view.running.id);
      });
      // onKey precedes the corresponding onData synchronously. Paste, IME
      // composition and terminal-generated replies must not submit a turn.
      let finishingKey: string | undefined;
      const keys = term.onKey(({ key, domEvent }) => {
        const mode = current.current.session.inputFinish;
        finishingKey = undefined;
        if (!mode || domEvent.isComposing || domEvent.keyCode === 229 || domEvent.repeat ||
            domEvent.ctrlKey || domEvent.altKey || domEvent.metaKey) return;
        const enter = domEvent.key === "Enter" && (key === "\r" || key === "\n");
        const choice = mode === "key" && [...key].length === 1 && key === domEvent.key && key >= " ";
        if (enter || choice) finishingKey = key;
      });
      const data = term.onData((text) => {
        const submit = finishingKey === text;
        finishingKey = undefined;
        if (!send(new TextEncoder().encode(text), submit)) return;
        if (!current.current.session.inputFinish && nativeSymbol && text.includes("\r")) nativeSubmitted.current = true;
        sudoFeedback.current?.(text);
        if (
          (rawCommand.current.markedPrompt || shellRef.current.prompt) &&
          text.includes("\r")
        ) {
          rawCommand.current.running = true;
        }
      });
      const binary = term.onBinary((text) =>
        send(Uint8Array.from(text, (c) => c.charCodeAt(0))),
      );
      term.attachCustomKeyEventHandler((event) => {
        if (event.isComposing || event.type !== "keydown") return true;
        // Let WebView2 deliver the native paste event instead of sending ^V to the PTY.
        if (windows && event.ctrlKey && !event.altKey && !event.metaKey &&
            !event.shiftKey && event.key.toLowerCase() === "v") return false;
        const action = terminalShortcutAction(event);
        if (!action) return true;
        event.preventDefault();
        event.stopPropagation();
        if (action === "copy") void callbacks.current.copy();
        else if (action === "paste") void callbacks.current.pasteClipboard();
        else if (action === "find") callbacks.current.openSearch();
        else if (action === "clear") clearScreen();
        else callbacks.current.openContextMenu();
        return false;
      });
      const onPaste = (event: ClipboardEvent) => {
        if (!event.clipboardData) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        callbacks.current.reviewPaste(
          event.clipboardData.getData("text/plain"),
        );
      };
      element.addEventListener("paste", onPaste, true);
      const updateTheme = () => {
        const style = getComputedStyle(element),
          get = (key: string, fallback: string) =>
            solidColor(
              style.getPropertyValue(key).trim() || fallback,
              fallback,
            );
        const background = get("--oria-color-bg", "#151515"),
          foreground = get("--oria-color-fg", "#dddddd");
        const dark =
          parseInt(background.slice(1, 3), 16) * 299 +
            parseInt(background.slice(3, 5), 16) * 587 +
            parseInt(background.slice(5, 7), 16) * 114 <
          128000;
        const palette = dark
          ? [
              "#555555",
              "#e06c75",
              "#98c379",
              "#e5c07b",
              "#61afef",
              "#c678dd",
              "#56b6c2",
              "#d0d0d0",
              "#808080",
              "#ff7b86",
              "#b1de8d",
              "#ffdc91",
              "#86c5ff",
              "#e59bff",
              "#80d8e3",
              "#ffffff",
            ]
          : [
              "#202020",
              "#a22b35",
              "#337222",
              "#806000",
              "#205aab",
              "#833fa3",
              "#006b78",
              "#555555",
              "#666666",
              "#b82c36",
              "#356a26",
              "#806000",
              "#2457a1",
              "#8036a2",
              "#006a76",
              "#222222",
            ];
        const names = [
          "black",
          "red",
          "green",
          "yellow",
          "blue",
          "magenta",
          "cyan",
          "white",
          "brightBlack",
          "brightRed",
          "brightGreen",
          "brightYellow",
          "brightBlue",
          "brightMagenta",
          "brightCyan",
          "brightWhite",
        ];
        palette.forEach((value, index) =>
          transcript.current?.style.setProperty(
            "--terminal-ansi-" + index,
            value,
          ),
        );
        term.options.theme = {
          ...Object.fromEntries(
            names.map((name, index) => [name, palette[index]]),
          ),
          // Let the shared workspace material provide opacity and blur.
          background: `${background}00`,
          foreground,
          cursor: foreground,
          cursorAccent: background,
          selectionBackground: get("--oria-color-primary", "#3178a0") + "55",
          selectionInactiveBackground:
            get("--oria-color-primary", "#3178a0") + "55",
        };
      };
      updateTheme();
      const themes = new MutationObserver(updateTheme);
      themes.observe(document.documentElement, { attributes: true });
      const onReduced = () => {
        term.options.cursorBlink = !reduced.matches;
      };
      reduced.addEventListener("change", onReduced);
      let ptyCols = session.cols;
      let ptyRows = session.rows;
      let sendingSize = false;
      const syncPty = async () => {
        const { cols, rows } = term;
        if (
          sendingSize ||
          current.current.session.finishedAt !== null ||
          (cols === ptyCols && rows === ptyRows)
        )
          return;
        sendingSize = true;
        try {
          await bridge.resizeTerminal(session.id, clientId, cols, rows);
          ptyCols = cols;
          ptyRows = rows;
        } catch {
          // The session may have ended. A later fit can retry a live PTY.
        } finally {
          sendingSize = false;
          if (!disposed && (cols !== term.cols || rows !== term.rows))
            void syncPty();
        }
      };
      // Resizing xterm reflows its scrollback and can trigger a full ConPTY redraw.
      // Let the pane track the pointer at display speed and sample its latest grid.
      let fitTimer: number | undefined;
      let nextFit = 0;
      const resize = () => {
        if (disposed || !current.current.visible || fitTimer !== undefined)
          return;
        fitTimer = window.setTimeout(() => {
          fitTimer = undefined;
          if (
            !current.current.visible ||
            !element.clientWidth ||
            !element.clientHeight
          )
            return;
          const proposed = fit.proposeDimensions();
          if (!proposed) return;
          const cols = Math.max(2, Math.min(500, proposed.cols));
          const rows = Math.max(1, Math.min(300, proposed.rows));
          nextFit = performance.now() + 80;
          if (term.cols !== cols || term.rows !== rows)
            term.resize(cols, rows);
          void syncPty();
        }, Math.max(0, nextFit - performance.now()));
      };
      requestFit.current = resize;
      const sizes = new ResizeObserver(resize);
      sizes.observe(element);
      void document.fonts.ready.then(resize);
      resize();
      const channel = new bridge.Channel<TerminalFrame>();
      channel.onmessage = (frame) => {
        if (disposed || frame.id !== session.id || (lastFrame !== undefined && frame.sequence <= lastFrame))
          return;
        if (lastFrame !== undefined && frame.sequence !== lastFrame + 1) {
          current.current.onError("error.outputGap");
          void bridge.closeTerminal(session.id, clientId).catch(() => {});
          return;
        }
        lastFrame = frame.sequence;
        // The launch mode travels with the bytes so an early OSC cannot race a session snapshot.
        powerShellEditor = frame.powerShellEditor;
        term.write(new Uint8Array(frame.bytes), () => {
          if (!disposed) finishWindowsOutput();
          if (!disposed)
            void bridge
              .ackTerminal(session.id, clientId, frame.sequence)
              .catch(() => current.current.onError("error.outputGap"));
        });
      };
      void bridge.attachTerminal(session.id, clientId, channel).catch((error) => {
        if (!disposed) current.current.onError(String(error));
      });
      cleanup = () => {
        requestFit.current = null;
        clearTimeout(fitTimer);
        sizes.disconnect();
        themes.disconnect();
        reduced.removeEventListener("change", onReduced);
        element.removeEventListener("paste", onPaste, true);
        shellRef.current.send.current = null;
        clearObserved();
        nativeInput.current = null;
        nativeFeed.dispose();
        nativeDisplay.dispose();
        powerShellErase.dispose();
        shellMessages.dispose();
        commandMarkers.dispose();
        vscodeMarkers.dispose();
        alternate.dispose();
        keys.dispose();
        data.dispose();
        binary.dispose();
        clipboardGuard.dispose();
        terminal.current = null;
        search.current = null;
        term.dispose();
        void bridge.detachTerminal(session.id, clientId).catch(() => {});
      };
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [session.id, clientId]);
  useEffect(() => {
    Terminal.strings.promptLabel = t("input");
    Terminal.strings.tooMuchOutput = t("screenReaderOutputLimit");
    terminal.current?.textarea?.setAttribute(
      "aria-label",
      `${t("input")} ${session.endpoint}`,
    );
  }, [t, ready, session.endpoint]);
  useEffect(() => {
    if (!active || !ready || session.phase !== "running") return;
    // A different feature's modal may still be finishing its close animation.
    // Wait for that modal to leave before focusing once; never steal its focus.
    let frame = 0;
    const dialogs = new MutationObserver(() => schedule());
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (
          document.querySelector(
            '[role="dialog"][data-open], [role="alertdialog"][data-open]',
          )
        )
          return;
        dialogs.disconnect();
        const pane = transcript.current?.closest(".terminal-session-panel");
        if (
          pane?.contains(document.activeElement) ||
          window.getSelection()?.toString()
        )
          return;
        focusInput();
      });
    };
    dialogs.observe(document.body, { childList: true, subtree: true });
    schedule();
    return () => {
      cancelAnimationFrame(frame);
      dialogs.disconnect();
    };
  }, [active, ready, session.phase]);
  useEffect(() => {
    const pane = transcript.current;
    if (
      !pane ||
      !visible ||
      session.phase !== "running" ||
      showSearch ||
      paste !== null ||
      menuOpen
    )
      return;
    const panel = pane.closest<HTMLElement>(".terminal-session-panel") ?? pane;
    const controls =
      "button,a,input,textarea,select,[contenteditable=true],[role=option],[role=tab],[role=separator],[role=combobox]";
    const selectable = "pre,.xterm";
    let selecting = false;
    let frame = 0;
    const focusBlank = () => {
      const input = shellRef.current.editorInput.current;
      if (!input || input.readOnly) {
        focusInput();
        return;
      }
      const start = input.selectionStart,
        end = input.selectionEnd,
        direction = input.selectionDirection;
      input.focus({ preventScroll: true });
      input.setSelectionRange(start, end, direction);
    };
    const onMouseDown = (event: MouseEvent) => {
      if (
        event.ctrlKey ||
        event.button !== 0 ||
        !(event.target instanceof Element) ||
        event.target.closest(controls)
      )
        return;
      // WebKit can focus the containing tabpanel before the first drag movement.
      selecting = !!event.target.closest(selectable);
      if (selecting) return;
      event.preventDefault();
      const selection = window.getSelection();
      // Removing the native caret's own Range can leave a focused textarea
      // without an insertion point in WKWebView.
      if (
        selection &&
        !selection.isCollapsed &&
        selection.anchorNode?.parentElement?.closest("pre")
      )
        selection.removeAllRanges();
      focusBlank();
    };
    const endSelection = (event: MouseEvent) => {
      const wasSelecting = selecting;
      selecting = false;
      if (
        !wasSelecting ||
        event.button !== 0 ||
        event.ctrlKey ||
        event.detail > 1
      )
        return;
      // At mouseup the browser has finished creating the selection. A plain click in
      // the empty part of a preformatted line should behave like any other blank area.
      if (
        !window.getSelection()?.toString() &&
        !terminal.current?.hasSelection()
      )
        focusBlank();
    };
    const release = () => {
      selecting = false;
    };
    const recover = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const target = document.activeElement;
        if (
          panel.dataset.active !== "true" ||
          selecting ||
          window.getSelection()?.toString() ||
          terminal.current?.hasSelection() ||
          document.querySelector(
            '[role="dialog"][data-open], [role="alertdialog"][data-open], [role="menu"][data-open]',
          )
        )
          return;
        if (
          target === document.body ||
          target === panel ||
          target === pane ||
          (target &&
            panel.contains(target) &&
            target.matches(".shell-surface,.ssh-terminal-screen"))
        )
          focusBlank();
      });
    };
    const finishBlankClick = (event: MouseEvent) => {
      if (
        event.button !== 0 ||
        event.ctrlKey ||
        !(event.target instanceof Element) ||
        event.target.closest(controls + "," + selectable)
      )
        return;
      // Panel/tab click handlers can run after mousedown and focus their container.
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const target = document.activeElement;
        if (
          target === document.body ||
          target === panel ||
          (target && panel.contains(target) && !target.closest(controls)) ||
          target === shellRef.current.editorInput.current
        )
          focusBlank();
      });
    };
    panel.addEventListener("click", finishBlankClick);
    panel.addEventListener("mousedown", onMouseDown, true);
    window.addEventListener("mouseup", endSelection);
    window.addEventListener("blur", release);
    panel.addEventListener("focusout", recover);
    window.addEventListener("focus", recover);
    document.addEventListener("visibilitychange", recover);
    recover();
    return () => {
      cancelAnimationFrame(frame);
      panel.removeEventListener("click", finishBlankClick);
      panel.removeEventListener("mousedown", onMouseDown, true);
      window.removeEventListener("mouseup", endSelection);
      window.removeEventListener("blur", release);
      panel.removeEventListener("focusout", recover);
      window.removeEventListener("focus", recover);
      document.removeEventListener("visibilitychange", recover);
    };
  }, [visible, session.phase, showSearch, paste, menuOpen, shell.editing, focusInput]);
  useEffect(() => {
    if (terminal.current)
      terminal.current.options.disableStdin = readOnly || session.finishedAt !== null;
    const field = document.activeElement;
    const editingElsewhere = field?.matches("input, textarea, [contenteditable=true]") &&
      field !== shellRef.current.editorInput.current && !terminal.current?.element?.contains(field) && !field.matches("[readonly]");
    if (turn && active && visible && !editingElsewhere && !document.querySelector('[aria-modal="true"]')) focusInput();
  }, [session.finishedAt, readOnly, turn, active, visible, ready, showObservedInput, focusInput]);
  const draftId = agentDraft?.id;
  const previousDraft = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    if (previousDraft.current === draftId) return;
    previousDraft.current = draftId;
    const field = document.activeElement;
    if (active && visible && !showSearch && paste === null && !menuOpen &&
        (field === document.body || field === terminal.current?.textarea) &&
        !window.getSelection()?.toString() && !terminal.current?.hasSelection() &&
        !document.querySelector('[role="dialog"][data-open], [role="alertdialog"][data-open]')) {
      focusInput();
    }
  }, [draftId, active, visible, showSearch, paste, menuOpen, focusInput]);
  useEffect(() => {
    const el = transcript.current;
    if (visible && el && shell.prompt && !window.getSelection()?.toString()) {
      const keepPosition = shell.editing && readingFoldedCommand.current === latestCommand;
      if (!keepPosition) el.scrollTop = el.scrollHeight;
      readingFoldedCommand.current = null;
    }
  }, [shell.editing, visible, shell.prompt]);
  const showCommandEditor = (showObservedInput || (!readOnly && shell.editing)) && session.finishedAt === null && shell.prompt;
  const editorShortcut = (action: NonNullable<ReturnType<typeof terminalShortcutAction>>) => {
    if (action === "find") openSearch();
    else if (action === "clear") clearScreen();
    else if (action === "paste") void pasteClipboard();
    else openContextMenu();
  };
  const draftInput = agentDraft && (
    <CommandEditor key={agentDraft.id} inputRef={shell.editorInput}
      cwd={shell.prompt?.cwd ?? ""} powershell={shell.prompt?.powershell}
      profile={shell.prompt?.completionProfile} history={shell.history} visible={active}
      review={reviewPaste} shortcut={editorShortcut}
      submit={(value) => void actOnDraft(value.trim() ? value : null)}
      agentDraft={{
        line: editedDraft?.id === agentDraft.id ? editedDraft.line : agentDraft.command,
        pending: switching,
        change: (line) => setEditedDraft({ id: agentDraft.id, line }),
        clear: () => void actOnDraft(null),
      }} />
  );
  return (
    <div className="ssh-terminal-view">
      <PaneIdentity {...identity} session={session} agentActions={session.agentName && (
        <>
          {session.inputFinish && (
            <span className="terminal-session-notice" role="status" title={t("agentRequestsInput", { name: session.agentName })}>
              {t("agentRequestsInput", { name: session.agentName })}
            </span>
          )}
          {turn && session.inputFinish && (
            <Button type="button" size="xs" disabled={busy || switching || session.phase !== "running"}
              onClick={() => void changeAgentInput(false)}>
              {t("cancel")}
            </Button>
          )}
          <Button type="button" size="xs" variant="ghost" className="max-w-[60%]"
            title={t("takeOverAgent", { name: session.agentName })}
            disabled={busy || switching || session.phase !== "running"}
            onClick={() => void changeAgentInput(true)}>
            <span className="truncate">{t("takeOverAgent", { name: session.agentName })}</span>
          </Button>
        </>
      )} />
      {showSearch && (
        <div
          className="terminal-search-bar"
          role="search"
          aria-label={t("find")}
        >
          <SearchInput
            ref={searchInput}
            type="search"
            className="terminal-search"
            aria-label={t("find")}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                findMatch(e.shiftKey);
              }
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                setShowSearch(false);
                focusInput();
              }
            }}
          />
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("previous")}
            onClick={() => findMatch(true)}
          >
            <ArrowUpIcon aria-hidden="true" />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("next")}
            onClick={() => findMatch(false)}
          >
            <ArrowDownIcon aria-hidden="true" />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={t("closeSearch")}
            onClick={() => {
              setShowSearch(false);
              focusInput();
            }}
          >
            <XIcon aria-hidden="true" />
          </Button>
        </div>
      )}
      <div
        className={"shell-transcript" + (shell.prompt ? " integrated" : "")}
        data-fullscreen={fullScreen || undefined}
        data-command-running={!!shell.running?.command || undefined}
        data-text-selection={highlights.length > 0 || undefined}
        ref={transcript}
        onScroll={event => {
          const pane = event.currentTarget;
          if (liveCommand && pane.clientHeight) {
            const awayFromEnd = pane.scrollHeight - pane.clientHeight - pane.scrollTop >= 2;
            readingFoldedCommand.current = liveFolded && awayFromEnd ? liveCommand.id : null;
          }
        }}
      >
        <ContextMenu
          open={menuOpen}
          onOpenChange={(open) => {
            setMenuOpen(open);
            if (open) {
              setKeyboardAnchor(null);
              setCanCopy(!!menuSelection.current);
            }
          }}
        >
          <ContextMenuTrigger
            className="shell-surface"
            onPointerDownCapture={(event) => {
              if (event.button === 2 || (event.button === 0 && event.ctrlKey))
                rememberSelection();
            }}
            onMouseDownCapture={(event) => {
              if (
                (event.button === 2 || (event.button === 0 && event.ctrlKey)) &&
                menuSelection.current
              )
                event.preventDefault();
            }}
            onContextMenuCapture={() => {
              if (!menuSelection.current) rememberSelection();
            }}
            onKeyDown={(event) => {
              if (
                event.target instanceof Element &&
                event.target.closest("pre") &&
                terminalShortcutAction(event) === "copy"
              ) {
                event.preventDefault();
                void copy();
              }
            }}
            data-ssh-terminal="true"
            data-selectable="true"
          >
            <CommandHistory
              blocks={shell.blocks}
              previewPositions={previewPositions.current}
              pane={transcript}
              latestCommand={latestCommand}
              foldedCommands={shell.foldedCommands}
              limitedOutputs={shell.limitedOutputs}
              autoLimit={shell.autoLimitOutput}
              toggleCommand={shell.toggleCommand}
              toggleOutput={shell.toggleOutput}
              copy={copyBlock}
              focus={focusInput}
            />
            <div
              className="shell-current-block"
              data-live-output={!!liveCommand || undefined}
              data-output-folded={liveFolded || undefined}
            >
              <div className="shell-sticky">
                {shell.prompt && (shell.editing || shell.running || shell.nativePrompt) && (
                  <CommandHeader
                    key={shell.running?.id ?? "draft"}
                    copy={copy}
                    readCopy={() => {
                      if (!shell.running)
                        return {
                          command: shell.editorInput.current?.value ?? "",
                          output: "",
                        };
                      const term = terminal.current,
                        command = shell.running.command;
                      const output = term
                        ? captureOutput(term, false, undefined, shell.running.powershell).output
                        : "";
                      return {
                        command,
                        output: shell.running.powershell ? output : commandOutput(command, output),
                      };
                    }}
                    prompt={shell.running || shell.prompt}
                    directory={
                      shell.editing
                        ? { query: shell.query, changed: shell.changed }
                        : undefined
                    }
                    focus={focusInput}
                    command={shell.running?.command}
                    commandFolded={liveCommandFolded}
                    toggleCommand={
                      shell.running
                        ? () => shell.toggleCommand(shell.running!.id)
                        : undefined
                    }
                    limited={
                      !!shell.running &&
                      shell.limitedOutputs.get(shell.running.id)
                    }
                    toggleOutput={
                      shell.running
                        ? () => shell.toggleOutput(shell.running!.id)
                        : undefined
                    }
                  />
                )}
                {showCommandEditor && (draftInput || (
                    <CommandEditor
                      key={showObservedInput ? turn ?? (readOnly ? "observer" : "owner") : "editor"}
                      observedLine={showObservedInput && readOnly ? echoedLine ?? "" : undefined}
                      nativeComplete={showObservedInput && !readOnly ? (line) => nativeInput.current?.(line, "complete") : undefined}
                      query={showObservedInput ? undefined : shell.query}
                      history={shell.history}
                      inputRef={shell.editorInput}
                      cwd={showCommandEditor.cwd}
                      powershell={showCommandEditor.powershell}
                      profile={showCommandEditor.completionProfile}
                      visible={active}
                      submit={(value) =>
                        showObservedInput ? nativeInput.current?.(value, "run") : terminal.current && shell.release(value, false, terminal.current)
                      }
                      raw={(value) =>
                        showObservedInput ? nativeInput.current?.(value, "raw") : terminal.current && shell.release(value, true, terminal.current)
                      }
                      review={reviewPaste}
                      shortcut={editorShortcut}
                    />
                  ))}
                {liveCommand && (
                  <pre
                    className="shell-command"
                    data-selectable="true"
                    tabIndex={-1}
                  >
                    {promptSymbol(liveCommand.powershell)} {liveCommand.command}
                  </pre>
                )}
              </div>
              <div
                className={
                  liveFolded
                    ? "shell-live-viewport scroll-fade"
                    : "shell-live-viewport"
                }
              >
                <div className="shell-screen-clip">
                  <div
                    ref={container}
                    className={
                      "ssh-terminal-screen" +
                      (screenHidden ? " shell-screen-hidden" : "")
                    }
                  >
                    <div ref={terminalHost} className="shell-terminal-grid" />
                    {ready && session.finishedAt === null && (
                      <SudoPrompt terminal={terminal.current} local={!!session.local} feedback={sudoFeedback} />
                    )}
                  </div>
                </div>
              </div>
              {!showCommandEditor && draftInput && (
                <div className="shell-agent-draft-fallback">{draftInput}</div>
              )}
            </div>
          </ContextMenuTrigger>
          {highlights.length > 0 && (
            <div aria-hidden="true" className="shell-selection">
              {highlights.map((rect, i) => (
                <i key={i} style={rect} />
              ))}
            </div>
          )}
          <ContextMenuContent
            aria-label={t("tools")}
            data-ssh-terminal-menu="true"
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) return;
              const nativePaste =
                !event.altKey &&
                !event.shiftKey &&
                (event.metaKey || event.ctrlKey) &&
                event.key.toLowerCase() === "v";
              const action =
                terminalShortcutAction(event) ||
                (nativePaste ? "paste" : undefined);
              if (!action) return;
              event.preventDefault();
              event.stopPropagation();
              setMenuOpen(false);
              if (action === "copy") void copy(menuSelection.current);
              else if (
                action === "paste" &&
                session.phase === "running" &&
                ready
              )
                void pasteClipboard();
              else if (action === "find" && ready) openSearch();
              else if (action === "clear" && ready) clearScreen();
            }}
            anchor={
              keyboardAnchor
                ? {
                    getBoundingClientRect: () =>
                      DOMRect.fromRect({
                        ...keyboardAnchor,
                        width: 0,
                        height: 0,
                      }),
                  }
                : undefined
            }
            finalFocus={() => {
              if (
                !active ||
                paste !== null ||
                document.querySelector(
                  '[role="dialog"][data-open], [role="alertdialog"][data-open]',
                )
              )
                return false;
              return showSearch
                ? searchInput.current
                : shell.editorInput.current ||
                    terminal.current?.textarea ||
                    false;
            }}
          >
            <ContextMenuItem
              disabled={!canCopy}
              onClick={() => void copy(menuSelection.current)}
            >
              <CopyIcon aria-hidden="true" />
              {t("copy")}
              <ContextMenuShortcut>
                {mac ? "⌘C" : "Ctrl+Shift+C"}
              </ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem
              disabled={!canEdit || session.phase !== "running" || !ready}
              onClick={() => void pasteClipboard()}
            >
              <ClipboardPasteIcon aria-hidden="true" />
              {t("paste")}
              <ContextMenuShortcut>
                {mac ? "⌘V" : windows ? "Ctrl+V" : "Ctrl+Shift+V"}
              </ContextMenuShortcut>
            </ContextMenuItem>
            {!session.agentName && agents?.map(agent => {
              const shared = session.local && session.historyReader === agent.id;
              const localAllowed = agent.localAccess !== "deny";
              const canShare = session.local && (shared || localAllowed && agent.effectiveLocal.terminalread !== "deny");
              const loginId = session.loginId ?? `primary:${session.hostId}`;
              const account = agent.accountPolicies[session.hostId]?.accounts.find(
                item => item.id === loginId,
              );
              const canDelegate = session.phase === "running" && (session.local
                ? localAllowed && agent.effectiveLocal.terminalattach !== "deny"
                : account?.canDelegateTerminal === true);
              const shareWith = async (historyOnly: boolean) => {
                setSwitching(true);
                try {
                  await historyWrites.current;
                  if (historyOnly) await invoke("share_local_terminal_history", {id:session.id,clientId,agent:shared ? null : agent.id});
                  else await invoke("delegate_terminal", {id:session.id,clientId,agent:agent.id,atPrompt:shellRef.current.atPrompt() && !shellRef.current.nativePrompt});
                } catch (e) {onError(String(e));} finally {setSwitching(false);}
              };
              return <Fragment key={agent.id}>
                {canShare && <ContextMenuItem disabled={switching || busy} onClick={() => void shareWith(true)}>
                  {t(shared ? "stopSharingHistory" : "shareHistory", {name:agent.name})}
                </ContextMenuItem>}
                {canDelegate && <ContextMenuItem disabled={switching || busy} onClick={() => void shareWith(false)}>
                  {t("delegateTerminal", {name:agent.name})}
                </ContextMenuItem>}
              </Fragment>;
            })}
            <ContextMenuItem disabled={!ready} onClick={openSearch}>
              <SearchIcon aria-hidden="true" />
              {t("find")}
              <ContextMenuShortcut>{mac ? "⌘F" : "Ctrl+F"}</ContextMenuShortcut>
            </ContextMenuItem>
            <ContextMenuItem disabled={!ready} onClick={clearScreen}>
              <BroomSparklesIcon aria-hidden="true" />
              {t("clear")}
              <ContextMenuShortcut>
                {mac ? "⌘K" : "Ctrl+Shift+K"}
              </ContextMenuShortcut>
            </ContextMenuItem>
          </ContextMenuContent>
        </ContextMenu>
      </div>
      <AnimatePresence onExitComplete={() => {
        const pending = pendingPasteAfterClose.current;
        pendingPasteAfterClose.current = null;
        if (pending?.target === currentPasteTarget.current) pasteText(pending.text);
        focusInput();
      }}>
        {paste !== null && (
          <Modal
            key="paste"
            title={t(paste.kind === "manual" ? "paste" : "pasteTitle")}
            description={paste.kind === "manual"
              ? t("pasteManualHint", { shortcut: mac ? "⌘V" : "Ctrl+V" })
              : t("pasteHint")}
            initialFocus={paste.kind === "manual" ? manualPasteInput : undefined}
            close={() => setPaste(null)}
          >
            {paste.kind === "manual" ? (
              <Textarea ref={manualPasteInput} aria-label={t("paste")} onPaste={(event) => {
                event.preventDefault();
                reviewPaste(event.clipboardData.getData("text/plain"), true);
              }} />
            ) : (
              <pre className="preset-script" data-selectable="true">
                {displayPaste(paste.text)}
              </pre>
            )}
            <ModalActions>
              <Button
                type="button"
                variant="ghost"
                onClick={() => setPaste(null)}
              >
                {t("cancel")}
              </Button>
              {paste.kind === "review" && (
                <Button
                  type="button"
                  variant="primary-soft"
                  disabled={!pasteTarget}
                  onClick={() => pasteAfterDialog(paste.text)}
                >
                  {t("sendPaste")}
                </Button>
              )}
            </ModalActions>
          </Modal>
        )}
      </AnimatePresence>
    </div>
  );
}
