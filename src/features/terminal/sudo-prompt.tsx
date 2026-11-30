import type { Terminal } from "@xterm/xterm";
import { LockKeyholeIcon } from "lucide-react";
import { useLayoutEffect, useRef, type RefObject } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

type Feedback = (text: string) => void;

// Count input already queued for the PTY. Keep only a count, including when
// pasting or composing text. null means the current entry was submitted.
export function sudoFeedbackCount(count: number | null, text: string) {
  if (text.startsWith("\x1b[200~") && text.endsWith("\x1b[201~"))
    text = text.slice(6, -6);
  else if (text.includes("\x1b")) return count;
  for (const char of text) {
    switch (char) {
      case "\r":
      case "\n":
      case "\x03":
      case "\x04":
      case "\x1a":
        return null;
      case "\x15":
        count = 0;
        break;
      case "\b":
      case "\x7f":
        count = Math.max(0, (count ?? 0) - 1);
        break;
      default:
        if (char >= " ") count = (count ?? 0) + 1;
    }
  }
  return count;
}

export function matchPasswordPrompt(text: string, local: boolean) {
  const named = /^\[sudo\] password for ([^:\r\n]{1,256}): *([*•]*)$/i.exec(
    text,
  );
  if (named) return { account: named[1], echoed: named[2].length };
  const bare = local && /^Password: *([*•]*)$/i.exec(text);
  return bare ? { account: "", echoed: bare[1].length } : null;
}

export function SudoPrompt({
  terminal,
  local,
  feedback,
}: {
  terminal: Terminal | null;
  local: boolean;
  feedback: RefObject<Feedback | null>;
}) {
  const { t } = useTranslation("terminal");
  const label = useRef<HTMLDivElement>(null);
  const account = useRef<HTMLElement>(null);
  const hint = useRef<HTMLSpanElement>(null);
  const dots = useRef<HTMLElement>(null);
  const screen = terminal?.element?.querySelector<HTMLElement>(".xterm-screen");

  useLayoutEffect(() => {
    const overlay = label.current,
      name = account.current;
    const placeholder = hint.current,
      mask = dots.current;
    const rows = screen?.querySelector(".xterm-rows");
    if (!terminal || !overlay || !name || !placeholder || !mask || !rows)
      return;
    let marked: Element | null = null;
    let promptLine = -1;
    let count: number | null = 0;
    let echoed = 0;
    const drawCount = () => {
      placeholder.hidden = count !== 0;
      // Additional dots beyond the visible line do not need DOM text.
      mask.textContent = "•".repeat(Math.min(count ?? 0, terminal.cols));
    };
    const input: Feedback = (text) => {
      const next = sudoFeedbackCount(count, text);
      if (next === count) return;
      count = next;
      drawCount();
    };
    const paint = () => {
      const buffer = terminal.buffer.active;
      const cursor = buffer.baseY + buffer.cursorY;
      const line = buffer.getLine(cursor);
      const y = cursor - buffer.viewportY;
      const first = line?.translateToString(false, 0, 1);
      const match =
        buffer.type === "normal" &&
        line &&
        !line.isWrapped &&
        (first === "[" || (local && first?.toLowerCase() === "p")) &&
        line.translateToString(true, buffer.cursorX).trim() === ""
          ? matchPasswordPrompt(
              line.translateToString(false, 0, buffer.cursorX),
              local,
            )
          : null;
      if (
        match &&
        (cursor !== promptLine || name.textContent !== match.account)
      ) {
        count = 0;
        echoed = 0;
        name.textContent = match.account;
        drawCount();
      }
      promptLine = match ? cursor : -1;
      feedback.current = match ? input : null;
      if (match && match.echoed !== echoed) {
        // Some sudo policies already echo asterisks. Their count is authoritative.
        echoed = match.echoed;
        if (count !== null && count !== echoed) {
          count = echoed;
          drawCount();
        }
      }
      const row =
        match && y >= 0 && y < terminal.rows && !terminal.hasSelection()
          ? rows.children.item(y)
          : null;
      if (marked !== row) {
        marked?.removeAttribute("data-sudo-prompt");
        row?.setAttribute("data-sudo-prompt", "");
        marked = row;
      }
      if (!row) {
        if (!overlay.hidden) overlay.hidden = true;
        if (!match && count !== 0) {
          count = 0;
          drawCount();
        }
        return;
      }
      if (overlay.hidden) overlay.hidden = false;
      overlay.style.top = (y / terminal.rows) * 100 + "%";
      overlay.style.height = 100 / terminal.rows + "%";
    };
    paint();
    const draw = terminal.onRender(paint);
    const selection = terminal.onSelectionChange(paint);
    return () => {
      draw.dispose();
      selection.dispose();
      feedback.current = null;
      marked?.removeAttribute("data-sudo-prompt");
      overlay.hidden = true;
      mask.textContent = "";
    };
  }, [screen, terminal, local, feedback]);

  return screen
    ? createPortal(
        <div
          ref={label}
          className="shell-sudo-prompt"
          aria-hidden="true"
          hidden
        >
          <LockKeyholeIcon />
          <bdi ref={account} />
          <div className="shell-sudo-entry">
            <span ref={hint}>{t("sudoPasswordHint")}</span>
            <i ref={dots} />
          </div>
        </div>,
        screen,
      )
    : null;
}
