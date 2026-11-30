import {
  FilePenLine,
  FileText,
  FolderSearch,
  FolderPlus,
  Hourglass,
  Network,
  Palette,
  Search,
  Server,
  ServerPlus,
  Boxes,
  PackagePlus,
  ShieldQuestionMark,
  SquareTerminal,
  Upload,
  Download,
  ArrowRightLeft,
  BookOpen,
  Info,
  Link2,
  ImageIcon,
  LayoutDashboard,
  Move,
  LibraryBig,
  Save,
  ScanEye,
  FileSliders,
  Cable,
  ListChecks,
  ListTree,
  Keyboard,
  CircleX,
  KeyRound,
  Trash2,
  Play,
  Pause,
} from "lucide-react";
import { activityCaption, type ActivityOutcome } from "./activity-caption";
import type { LucideIcon } from "lucide-react";
import { TraceIcon, TraceLine, TraceTitle } from "@/components/ui/trace";
import { useTranslation } from "react-i18next";

const actions: Record<string, [string, LucideIcon]> = {
  "host add": ["host", ServerPlus],
  "service run": ["run", Boxes],
  "service start": ["startService", Boxes],
  "service stop": ["stopService", Boxes],
  "service restart": ["restartService", Boxes],
  "service add": ["config", PackagePlus],
  "forward add": ["config", Network],
  "config apply": ["config", Save],
  "theme create": ["theme", Palette],
  "theme use": ["switchTheme", Palette],
  "forward start": ["forward", Network],
  "forward stop": ["stopForward", Network],
  "service open": ["openService", Network],
  "forward open": ["openService", Network],
  "terminal open": ["terminal", SquareTerminal],
  "terminal request-input": ["humanInput", Keyboard],
  "task terminal": ["terminal", SquareTerminal],
  "file read": ["read", FileText],
  "task read": ["read", FileText],
  "file write": ["write", FilePenLine],
  "task write": ["write", FilePenLine],
  "task files": ["listFiles", FolderSearch],
  "file list": ["listFiles", FolderSearch],
  "transfer upload": ["upload", Upload],
  "transfer download": ["download", Download],
  "transfer between": ["relay", ArrowRightLeft],
  "task wait": ["wait", Hourglass],
  "operation wait": ["wait", Hourglass],
};

const groupIcons: Record<string, LucideIcon> = {
  help: BookOpen,
  version: Info,
  pair: Link2,
  icon: ImageIcon,
  host: Server,
  capabilities: ShieldQuestionMark,
  canvas: LayoutDashboard,
  config: FileSliders,
  service: Boxes,
  forward: Network,
  theme: Palette,
  file: FileText,
  exec: SquareTerminal,
  terminal: SquareTerminal,
  task: ListChecks,
  operation: ListTree,
};
const commandIcons: Record<string, LucideIcon> = {
  "service connect": Network,
  "file mkdir": FolderPlus,
  "file rename": FilePenLine,
  "transfer pause": Pause,
  "transfer resume": Play,
  "terminal close": CircleX,
  "config preview": ScanEye,
  "canvas move": Move,
  "canvas local move": Move,
  "canvas port get": Cable,
  "canvas port set": Cable,
  "canvas port reset": Cable,
  "service template list": LibraryBig,
  "service template show": LibraryBig,
  "service template draft": LibraryBig,
  "task delete": Trash2,
  "task run": Play,
  "terminal key": Keyboard,

  "operation cancel": CircleX,
};

const waitingLabels = {
  approval: "cliActivity.approval",
  authentication: "agentAccess.authenticationRequired",
  fingerprint: "agentAccess.fingerprintRequired",
  terminalInput: "cliActivity.humanInput",
  transferPaused: "files:paused",
  transferConflict: "files:conflict",
} as const;

export type ActivityWait = keyof typeof waitingLabels;

const waitingIcons: Record<ActivityWait, LucideIcon> = {
  approval: ShieldQuestionMark,
  authentication: KeyRound,
  fingerprint: KeyRound,
  terminalInput: Keyboard,
  transferPaused: Pause,
  transferConflict: FileText,
};

export function ActivityLine({
  verb,
  target,
  waitingFor,
  recent = false,
  outcome,
  compact = false,
  announce = false,
  resourceIcon,
}: {
  verb?: string;
  target?: string;
  waitingFor?: ActivityWait;
  recent?: boolean;
  outcome?: ActivityOutcome;
  compact?: boolean;
  announce?: boolean;
  resourceIcon?: React.ReactNode;
}) {
  const { t } = useTranslation("tunnel");
  const query =
    /(?:^| )(list|show|status|get|icons|logins|help|version|capabilities|tokens|history|last|sessions)$/.test(
      verb ?? "",
    );
  const [action, defaultIcon] = actions[verb ?? ""] ??
    (query ? ["query", Search] : ["run", SquareTerminal]);
  const Icon = waitingFor ? waitingIcons[waitingFor]
    : verb ? actions[verb]?.[1] ?? commandIcons[verb] ?? groupIcons[verb.split(" ")[0]] ?? defaultIcon
    : defaultIcon;
  const description = waitingFor
    ? t(waitingLabels[waitingFor])
    : activityCaption(verb, outcome, t) ?? t("cliActivity." + action);
  const caption = [description, target].filter(Boolean).join(" ");
  return (
    <TraceLine
      aria-live={announce ? "polite" : undefined}
      aria-atomic={announce || undefined}
      status={recent ? undefined : waitingFor ? "pending" : "running"}
      className={compact ? "agent-toolbar-trace" : undefined}
    >
      <TraceIcon>{resourceIcon ?? <Icon className="size-3.5" />}</TraceIcon>
      <TraceTitle className="agent-live-caption" title={caption}>
        {caption}
      </TraceTitle>
    </TraceLine>
  );
}
