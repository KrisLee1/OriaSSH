import { useSavedCommands } from "./saved-commands";
import { matchingCommands } from "./saved-command-model";

import { SaveCommandPopover } from "./save-command-popover";
import {
  useMemo,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import {
  ChevronDown,
  ChevronRight,
  Ellipsis,
  Folder,
  File,
  Terminal as TerminalIcon,
} from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from "@/components/ui/dropdown-menu";
import { TerminalPath, type DirectoryNavigation } from "./terminal-path";
import {
  completionWord,
  completionProfile,
  type CompletionProfile,
  commandTranscript,
  exceedsPreviewHeight,
  insertCandidate,
  promptSymbol,
  type Prompt,
  type ShellQuery,
  type TerminalCopyText,
} from "./shell-editor";
import {
  completionInputLimit,
  completionListLimit,
  completionPlan,
} from "./command-completion";
import { useShellMatches } from "./use-shell-matches";
import { needsPasteReview, terminalShortcutAction } from "./terminal-model";

export function CommandHeader({
  prompt,
  directory,
  command,
  commandFolded,
  toggleCommand,
  limited,
  toggleOutput,
  focus,
  readCopy,
  copy,
}: {
  readCopy: () => TerminalCopyText;
  copy: (text: string) => Promise<void>;
  prompt: Prompt;
  directory?: DirectoryNavigation;
  command?: string;
  commandFolded?: boolean;
  toggleCommand?: () => void;
  limited?: boolean;
  toggleOutput?: () => void;
  focus: () => void;
}) {
  const { t } = useTranslation("terminal");
  const [copyText, setCopyText] = useState<TerminalCopyText | null>(null);
  const restoreInput = useRef(false);
  const heading = useRef<HTMLDivElement>(null);
  const moreButton = useRef<HTMLButtonElement>(null);
  const restoreHeader = useRef(false);
  const [canLimitOutput, setCanLimitOutput] = useState(false);
  const hasOutputAction = !!toggleOutput;
  useLayoutEffect(() => {
    if (!copyText || !hasOutputAction) return;
    const owner = heading.current?.closest<HTMLElement>(
      ".shell-block,.shell-current-block",
    );
    const pane = owner?.closest<HTMLElement>(".shell-transcript");
    if (!owner || !pane) return;
    const pre = owner.querySelector<HTMLElement>(".shell-output-text");
    const live = owner.matches("[data-live-output]")
      ? owner.querySelector<HTMLElement>(".shell-live-viewport")
      : null;
    const measure = () => {
      if (live) {
        setCanLimitOutput(live.hasAttribute("data-long-output"));
        return;
      }
      if (!copyText.output) {
        setCanLimitOutput(false);
        return;
      }
      const lineHeight = parseFloat(getComputedStyle(owner).lineHeight);
      if (pre) {
        setCanLimitOutput(
          exceedsPreviewHeight(pre.scrollHeight, pane.clientHeight, lineHeight),
        );
        return;
      }
      // A collapsed command has no output DOM. Only one more line than the
      // cap is needed for the width-aware measurement, even for a huge record.
      const sample = copyText.output.split("\n", 19).join("\n");
      const probe = document.createElement("pre");
      probe.className = "shell-output-text shell-output-measure";
      probe.textContent = sample;
      owner.appendChild(probe);
      setCanLimitOutput(
        exceedsPreviewHeight(probe.scrollHeight, pane.clientHeight, lineHeight),
      );
      probe.remove();
    };
    measure();
    const sizes = new ResizeObserver(measure);
    sizes.observe(pane);
    if (pre) sizes.observe(pre);
    const changes = new MutationObserver(measure);
    if (live)
      changes.observe(live, {
        attributes: true,
        attributeFilter: ["data-long-output"],
      });
    return () => {
      sizes.disconnect();
      changes.disconnect();
    };
  }, [copyText, hasOutputAction, commandFolded]);
  const keepHeaderVisible = () => {
    // Keep this command visible when shortening a tall output above the viewport.
    const owner = heading.current?.closest(".shell-block,.shell-current-block");
    const pane = owner?.closest(".shell-transcript");
    if (owner && pane) {
      const offset =
        owner.getBoundingClientRect().top - pane.getBoundingClientRect().top;
      if (offset < 0) pane.scrollTop += offset;
    }
  };
  return (
    <div className="shell-heading" ref={heading}>
      {prompt.environments?.map((name) => (
        <span key={name} className="shell-environment" title={name}>
          ({name})
        </span>
      ))}
      <TerminalPath prompt={prompt} directory={directory} focus={focus} />
      {command && toggleCommand && (
        <button
          type="button"
          className="shell-fold"
          aria-expanded={!commandFolded}
          aria-label={t(commandFolded ? "expandCommand" : "collapseCommand", {
            command,
          })}
          onClick={() => {
            if (!commandFolded) keepHeaderVisible();
            toggleCommand();
          }}
        >
          {commandFolded ? (
            <ChevronRight size={14} />
          ) : (
            <ChevronDown size={14} />
          )}
        </button>
      )}
      {command && commandFolded && (
        <pre
          tabIndex={-1}
          data-selectable="true"
          className="shell-summary"
          title={command}
        >
          {promptSymbol(prompt.powershell)} {command}
        </pre>
      )}
      <DropdownMenu
        modal={false}
        open={copyText !== null}
        onOpenChange={(next) => {
          if (next) { restoreInput.current = false; restoreHeader.current = false; }
          setCopyText(next ? readCopy() : null);
        }}
      >
        <DropdownMenuTrigger
          ref={moreButton}
          openOnHover
          delay={0}
          closeDelay={350}
          className={buttonVariants({
            variant: "ghost",
            size: "icon-xs",
            className: "shell-block-more",
          })}
          aria-label={t("blockActions")}
        >
          <Ellipsis aria-hidden="true" />
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          aria-label={t("blockActions")}
          data-terminal-block-menu=""
          finalFocus={() => {
            if (restoreHeader.current) {
              moreButton.current?.focus({ preventScroll: true });
              return false;
            }
            if (restoreInput.current) {
              focus();
              return false;
            }
            return true;
          }}
        >
          {(["command", "output", "all"] as const).map((kind) => (
            <DropdownMenuItem
              key={kind}
              data-copy={kind}
              disabled={
                kind === "all"
                  ? !copyText?.command && !copyText?.output
                  : !copyText?.[kind]
              }
              onClick={() => {
                if (!copyText) return;
                const text =
                  kind === "all"
                    ? commandTranscript(copyText, prompt.powershell)
                    : copyText[kind];
                if (text) {
                  restoreInput.current = true;
                  void copy(text);
                }
                setCopyText(null);
              }}
            >
              {t(
                kind === "command"
                  ? "copyCommand"
                  : kind === "output"
                    ? "copyOutput"
                    : "copyAll",
              )}
            </DropdownMenuItem>
          ))}
          {toggleOutput && canLimitOutput && (
            <DropdownMenuItem
              data-output-action={limited ? "expand" : "collapse"}
              onClick={() => {
                restoreHeader.current = true;
                if (!limited) keepHeaderVisible();
                toggleOutput();
                setCopyText(null);
              }}
            >
              {t(limited ? "expandOutput" : "collapseOutput")}
            </DropdownMenuItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

function startsWith(value: string, prefix: string, powershell = false) {
  return (powershell ? value.toLowerCase() : value).startsWith(prefix);
}

type Draft = { line: string; cursor: number };
type Candidate = Draft & { label: string; kind?: "syntax" | "folder" | "file" };
const wholeCommand = (line: string): Candidate => ({
  line,
  cursor: line.length,
  label: line,
});
export function ShellInputRow({ powershell, children }: { powershell?: boolean; children: React.ReactNode }) {
  return (
    <div className="shell-edit" data-ssh-terminal="true" data-selectable="true">
      <span className="shell-dollar" aria-hidden="true">{promptSymbol(powershell)}</span>
      <div className="shell-input-body">{children}</div>
    </div>
  );
}

export function CommandEditor({
  query,
  history,
  submit,
  raw,
  review,
  inputRef,
  visible,
  cwd,
  powershell,
  profile,
  shortcut,
  observedLine,
  nativeComplete,
  agentDraft,
}: {
  query?: ShellQuery;
  observedLine?: string;
  nativeComplete?: (line: string) => void;
  history: string[];
  submit: (command: string) => void;
  raw?: (data: string) => void;
  review: (text: string) => void;
  inputRef: React.RefObject<HTMLTextAreaElement | null>;
  visible: boolean;
  cwd: string;
  powershell?: boolean;
  profile?: CompletionProfile;
  agentDraft?: {
    line: string;
    pending: boolean;
    change: (line: string) => void;
    clear: () => void;
  };
  shortcut: (
    action: NonNullable<ReturnType<typeof terminalShortcutAction>>,
  ) => void;
}) {
  const { t } = useTranslation("terminal");
  const [typedLine, setTypedLine] = useState("");
  const draft = agentDraft?.line ?? typedLine;
  const setLine = agentDraft?.change ?? setTypedLine;
  const line = observedLine ?? draft;
  const observing = observedLine !== undefined;
  const [draftCursor, setCursor] = useState(draft.length);
  const cursor = observedLine?.length ?? draftCursor;
  const library = useSavedCommands();
  const [manualMode, setMode] = useState<"complete" | "history" | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [saveDraft, setSaveDraft] = useState<string | null>(null);
  const [index, setIndex] = useState(0);
  const [savedChoice, setSavedChoice] = useState<string | null>(null);
  const [composing, setComposing] = useState(false);
  const matches = useMemo(
    () =>
      manualMode ||
      dismissed ||
      composing ||
      !library ||
      line.length > completionInputLimit
        ? []
        : matchingCommands(library.entries, line),
    [manualMode, dismissed, composing, library?.entries, line],
  );
  const mode = manualMode ?? (matches.length ? "saved" : null);
  const original = useRef<Draft>({ line: "", cursor: 0 });
  const restore = useRef<number | null>(agentDraft ? draft.length : null);
  const listId = useId();
  const list = useRef<HTMLDivElement>(null);
  const anchor = useRef<HTMLSpanElement>(null);
  const [placement, setPlacement] = useState({ left: 0, top: 20, up: false });
  const explicit = mode === "complete";
  const completing =
    visible &&
    !composing &&
    (explicit || (!mode && !dismissed)) &&
    line.length <= completionInputLimit;
  const plan = useMemo(
    () =>
      completing
        ? completionPlan(
            completionWord(line, cursor, powershell),
            profile ?? completionProfile(powershell),
            explicit,
          )
        : undefined,
    [completing, cursor, explicit, line, powershell, profile],
  );
  const remote = useShellMatches(
    query,
    cwd,
    query && plan?.query,
    plan?.word.prefix ?? "",
    explicit,
    !!powershell,
  );
  const prefix = mode === "history" ? original.current.line : line;
  const recent = useMemo(() => {
    if (prefix.length > completionInputLimit) return [];
    const typed = powershell ? prefix.toLowerCase() : prefix;
    return history.filter((value) => startsWith(value, typed, powershell));
  }, [history, powershell, prefix]);
  const candidates = useMemo(() => {
    if (mode === "saved")
      return matches.map((entry) => wholeCommand(entry.command));
    if (mode === "history") return recent.map(wholeCommand);
    if (!plan) return [];

    const { word, names, leader } = plan;
    const result: Candidate[] = [];
    const seen = new Set([powershell ? line.toLowerCase() : line]);
    const append = (candidate: Candidate) => {
      const key = powershell ? candidate.line.toLowerCase() : candidate.line;
      if (seen.has(key)) return;
      seen.add(key);
      result.push(candidate);
    };
    const appendHistory = () => {
      if (!line || cursor !== line.length || word.comment) return;
      const typed = powershell ? line.toLowerCase() : line;
      for (const value of recent) {
        if (result.length >= completionListLimit) return;
        append(wholeCommand(value));
      }
      for (const entry of library?.entries ?? []) {
        if (result.length >= completionListLimit) return;
        if (startsWith(entry.command, typed, powershell))
          append(wholeCommand(entry.command));
      }
    };
    if (!explicit && word.command) appendHistory();
    const syntaxWord = { ...word, prefix: "", kind: "commands" as const };
    const syntaxLimit = word.command && !word.prefix ? 32 : completionListLimit;
    for (const name of names) {
      if (result.length >= syntaxLimit) break;
      append({
        ...insertCandidate(line, syntaxWord, name, leader),
        label: name,
        kind: "syntax",
      });
    }
    for (const name of remote) {
      if (result.length >= completionListLimit) break;
      append({
        ...insertCandidate(line, word, name, leader),
        label: name,
        kind:
          plan.query === "commands"
            ? "syntax"
            : name.endsWith("/") || (powershell && name.endsWith("\\"))
              ? "folder"
              : "file",
      });
    }
    appendHistory();
    return result;
  }, [
    cursor,
    explicit,
    library?.entries,
    line,
    matches,
    mode,
    plan,
    powershell,
    recent,
    remote,
  ]);
  const historyOpen = mode === "history";
  const rows = historyOpen ? [...candidates].reverse() : candidates;
  const savedIndex = matches.findIndex((entry) => entry.id === savedChoice);
  const selectedRow =
    mode === "saved"
      ? savedIndex
      : historyOpen
        ? rows.length - 1 - index
        : Math.min(index, candidates.length - 1);
  const ghostIndex =
    plan && line && cursor === line.length && plan.word.prefix !== "-"
      ? candidates.findIndex(
          (item) =>
            item.line.length > line.length &&
            startsWith(
              item.line,
              powershell ? line.toLowerCase() : line,
              powershell,
            ),
        )
      : -1;
  const ghost =
    ghostIndex >= 0 ? candidates[ghostIndex].line.slice(line.length) : "";
  const apply = (draft: Draft) => {
    if (observing) return;
    setSavedChoice(null);
    restore.current = draft.cursor;
    setLine(draft.line);
    setCursor(draft.cursor);
    if (inputRef.current && !observing) {
      inputRef.current.focus();
      inputRef.current.setSelectionRange(draft.cursor, draft.cursor);
    }
  };
  const [width, setWidth] = useState(0);
  const autoHeight =
    typeof CSS !== "undefined" && CSS.supports("field-sizing", "content");
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el || (autoHeight && !mode)) return;
    const resize = new ResizeObserver(([entry]) =>
      setWidth(entry.contentRect.width),
    );
    resize.observe(el);
    return () => resize.disconnect();
  }, [inputRef, autoHeight, mode]);
  useLayoutEffect(() => {
    if (restore.current !== null) {
      inputRef.current?.setSelectionRange(restore.current, restore.current);
      restore.current = null;
    }
    const el = inputRef.current;
    if (el && !autoHeight) {
      el.style.height = "0px";
      el.style.height = el.scrollHeight + "px";
    }
    if (mode && anchor.current && el) {
      const caret = anchor.current.getBoundingClientRect(),
        area = el.getBoundingClientRect();
      const pane = el.closest(".ssh-terminal-view")?.getBoundingClientRect();
      const origin = mode === "history" ? area : caret;
      const up =
        !!pane &&
        origin.top - pane.top > 135 &&
        (mode === "history" || pane.bottom - origin.bottom < 135);
      setPlacement({
        left:
          mode === "history"
            ? 0
            : Math.max(0, Math.min(caret.left - area.left, area.width - 260)),
        top: (up ? origin.top - 5 : origin.bottom + 5) - area.top,
        up,
      });
    }
  }, [line, cursor, mode, width, inputRef, autoHeight]);
  useEffect(() => {
    const focused = document.activeElement;
    const pane = inputRef.current?.closest(".terminal-session-panel");
    if (
      visible && !observing && !agentDraft &&
      !(
        pane?.contains(focused) &&
        focused?.matches("button,input,[role=combobox]")
      ) &&
      !window.getSelection()?.toString() &&
      !focused?.closest(".shell-block pre") &&
      !document.querySelector('[role="dialog"][data-open]')
    )
      inputRef.current?.focus({ preventScroll: true });
  }, [visible, inputRef, observing, !!agentDraft]);
  useLayoutEffect(() => {
    const menu = list.current;
    const row = menu?.children[selectedRow];
    if (!menu || !(row instanceof HTMLElement)) return;
    const offset = row.offsetTop - menu.scrollTop;
    if (offset < 0) menu.scrollTop = row.offsetTop;
    else if (offset + row.offsetHeight > menu.clientHeight)
      menu.scrollTop = row.offsetTop + row.offsetHeight - menu.clientHeight;
  }, [mode, selectedRow, rows.length]);
  const accept = (i: number) => {
    setDismissed(true);
    if (candidates[i]) apply(candidates[i]);
    setMode(null);
  };
  const preview = (i: number) => {
    if (i < 0) {
      apply(original.current);
      setMode(null);
      return;
    }
    const entry = candidates[Math.min(i, candidates.length - 1)];
    if (entry) {
      setIndex(Math.min(i, candidates.length - 1));
      apply(entry);
    }
  };
  return (
    <ShellInputRow powershell={powershell}>
        <div aria-hidden="true" className="shell-mirror">
          <span>{line.slice(0, cursor)}</span>
          <span ref={anchor} className="shell-caret-anchor" />
          {line.slice(cursor)}
          <span className="shell-ghost">{ghost}</span>
        </div>
        <textarea
          ref={inputRef}
          data-agent-draft={agentDraft ? "" : undefined}
          aria-label={t(agentDraft ? "agentDraft" : "input")}
          aria-keyshortcuts={agentDraft ? "Enter Escape" : undefined}
          aria-busy={agentDraft?.pending || undefined}
          readOnly={observing || agentDraft?.pending}
          aria-autocomplete="both"
          aria-controls={mode && candidates.length ? listId : undefined}
          aria-activedescendant={
            mode && rows[selectedRow] ? listId + "-" + selectedRow : undefined
          }
          rows={1}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          value={line}
          onSelect={(e) => setCursor(e.currentTarget.selectionEnd)}
          onPointerDown={() => {
            setDismissed(true);
            setMode(null);
          }}
          onCompositionStart={() => {
            setSavedChoice(null);
            setComposing(true);
            setMode(null);
          }}
          onCompositionEnd={() => setComposing(false)}
          onPaste={(e) => {
            const text = e.clipboardData.getData("text/plain");
            if (
              needsPasteReview(text) ||
              new TextEncoder().encode(text).length > 256 * 1024
            ) {
              e.preventDefault();
              review(text);
            }
          }}
          onChange={(e) => {
            setSavedChoice(null);
            setDismissed(false);
            setLine(e.target.value);
            setCursor(e.target.selectionEnd);
            setIndex(0);
            if (mode === "history") setMode(null);
          }}
          onKeyDown={(e) => {
            if (composing || e.nativeEvent.isComposing ||
                (e.key === "Enter" && e.nativeEvent.keyCode === 229) || agentDraft?.pending) return;
            const action = terminalShortcutAction(e);
            if (action && action !== "copy") {
              e.preventDefault();
              shortcut(action);
              return;
            }
            if (observing && !["Tab", "ArrowUp", "ArrowDown", "Escape"].includes(e.key)) return;
            if (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey) {
              if (raw && ["c", "d", "l", "z", "r"].includes(e.key)) {
                e.preventDefault();
                raw(line + String.fromCharCode(e.key.charCodeAt(0) - 96));
                return;
              }
              if (e.key === "u") {
                e.preventDefault();
                apply({ line: line.slice(cursor), cursor: 0 });
                return;
              }
              if (e.key === "k") {
                e.preventDefault();
                apply({ line: line.slice(0, cursor), cursor });
                return;
              }
            }
            if (e.metaKey || e.ctrlKey || e.altKey) return;
            switch (e.key) {
              case "Tab":
                e.preventDefault();
                if (mode === "history" || mode === "saved") {
                  accept(mode === "saved" ? Math.max(0, savedIndex) : index);
                  return;
                }
                if (!observing && nativeComplete && !candidates.length && line && (plan?.query === "files" || plan?.query === "dirs" || mode === "complete")) {
                  nativeComplete(line);
                  return;
                }
                if (mode === "complete" && candidates.length)
                  setIndex(
                    (i) =>
                      (i + (e.shiftKey ? -1 : 1) + candidates.length) %
                      candidates.length,
                  );
                else {
                  setIndex(0);
                  setMode("complete");
                }
                break;
              case "ArrowUp":
              case "ArrowDown":
                if (
                  (!mode || (mode === "complete" && !candidates.length)) &&
                  e.key === "ArrowDown"
                ) {
                  if (!observing && library && line.trim() && !e.shiftKey) {
                    e.preventDefault();
                    setDismissed(true);
                    setMode(null);
                    setSaveDraft(line);
                  }
                  return;
                }
                e.preventDefault();
                if (!mode) {
                  original.current = { line, cursor };
                  setMode("history");
                  setIndex(0);
                  if (recent[0])
                    apply({ line: recent[0], cursor: recent[0].length });
                } else if (mode === "saved") {
                  const next =
                    e.key === "ArrowDown"
                      ? Math.min(savedIndex + 1, matches.length - 1)
                      : savedIndex < 0
                        ? matches.length - 1
                        : Math.max(0, savedIndex - 1);
                  setSavedChoice(matches[next].id);
                } else if (mode === "history")
                  preview(index + (e.key === "ArrowUp" ? 1 : -1));
                else
                  setIndex((i) =>
                    Math.max(
                      0,
                      Math.min(
                        candidates.length - 1,
                        i + (e.key === "ArrowDown" ? 1 : -1),
                      ),
                    ),
                  );
                break;
              case "ArrowRight":
                if (ghost && e.currentTarget.selectionStart === cursor) {
                  e.preventDefault();
                  accept(ghostIndex);
                }
                break;
              case "Escape":
                if (mode || ghost) {
                  e.preventDefault();
                  setDismissed(true);
                  if (mode === "history") apply(original.current);
                  setMode(null);
                } else if (agentDraft) {
                  e.preventDefault();
                  agentDraft.clear();
                }
                break;
              case "Enter":
                if (e.shiftKey) return;
                e.preventDefault();
                if (agentDraft && e.repeat) return;
                if (mode === "saved" && savedIndex >= 0) accept(savedIndex);
                else if (mode && mode !== "saved" && candidates.length)
                  accept(historyOpen ? index : selectedRow);
                else submit(line);
                break;
            }
          }}
        />
        {saveDraft !== null && library && visible && (
          <SaveCommandPopover
            anchor={inputRef}
            command={saveDraft}
            entries={library.entries}
            persist={library.persist}
            close={() => setSaveDraft(null)}
          />
        )}
        {mode && candidates.length > 0 && (
          <div
            ref={list}
            id={listId}
            role="listbox"
            aria-label={t(
              mode === "history"
                ? "recentCommands"
                : mode === "saved"
                  ? "savedCommands"
                  : "completions",
            )}
            data-mode={mode}
            className="shell-options shell-candidates floating-surface"
            style={{
              left: placement.left,
              maxWidth: `min(52ch, calc(100% - ${placement.left}px))`,
              top: placement.top,
              transform: placement.up ? "translateY(-100%)" : undefined,
            }}
          >
            {rows.map((candidate, i) => (
              <button
                type="button"
                key={mode === "saved" ? matches[i].id : candidate.line}
                id={listId + "-" + i}
                role="option"
                tabIndex={-1}
                aria-selected={i === selectedRow}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => accept(historyOpen ? rows.length - 1 - i : i)}
              >
                {candidate.kind === "folder" ? (
                  <Folder size={14} />
                ) : candidate.kind === "file" ? (
                  <File size={14} />
                ) : (
                  <TerminalIcon size={14} />
                )}
                <span title={candidate.label}>{candidate.label}</span>
              </button>
            ))}
          </div>
        )}
    </ShellInputRow>
  );
}
