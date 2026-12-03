import type { Pending, RuntimeScope } from "./access";

export type ActivityOutcome = "completed" | "failed" | "denied" | "cancelled" | "waiting" | "approval" | "input" | "unknown";

const queries: Record<string, string> = {
  help: "help", version: "version", capabilities: "capabilities",
  "host list": "hostList", "host logins": "hostLogins", "host icons": "icons",
  "canvas list": "canvasList", "canvas get": "position", "canvas local get": "position",
  "canvas port get": "portPosition", "config icons": "icons", "config list": "configList",
  "service list": "serviceList", "service template list": "templates", "service template show": "template",
  "forward list": "forwardList", "forward status": "forwardStatus",
  "theme list": "themes", "theme show": "theme", "theme template": "themeTemplate", "theme tokens": "tokens",
  "file list": "files", "file read": "file", "terminal sessions": "sessions", "terminal history": "history",
  "terminal last": "last", "terminal read": "terminalOutput", "terminal status": "terminalStatus",
  "task list": "tasks", "task status": "taskStatus", "task files": "files", "task read": "file",
  "operation list": "operations", "operation status": "opStatus",
};
const actions: Record<string, string> = {
  pair: "pair", "icon set": "iconSet", "icon clear": "iconClear", "host request": "access",
  "host add": "hostAdd", "host use-login": "login",
  "host test": "hostTest",
  "canvas move": "layout", "canvas local move": "layout", "canvas port set": "layout", "canvas port reset": "layout",
  "config preview": "preview", "config apply": "apply", "service template draft": "draft",
  "service run": "serviceRun", "service connect": "serviceConnect", "service open": "open", "forward open": "open", "forward open-browser": "browser",
  "forward start": "forwardStart", "forward stop": "forwardStop", "theme create": "themeCreate",
  "theme edit": "themeEdit", "theme delete": "themeDelete", "theme use": "themeUse",
  "file write": "write", "file mkdir": "mkdir", "file rename": "rename", "file delete local": "delete",
  "transfer upload": "upload", "transfer download": "download", "transfer between": "relay",
  "transfer pause": "transferPause", "transfer resume": "transferResume",
  exec: "exec", "exec local": "exec", "terminal open": "terminal", "terminal attach": "attachTerminal", "terminal execute": "exec", "terminal send": "send", "terminal key": "send", "terminal request-input": "input", "terminal close": "terminalClose",
  "task open": "taskOpen", "task extend": "taskExtend", "task wait": "taskWait", "task end": "taskEnd",
  "task write": "write", "task delete": "delete", "task terminal": "terminal", "task run": "taskRun", "task exec": "exec",
  "operation wait": "opWait", "operation cancel": "cancel",
};

export function activityCaption(
  verb: string | undefined,
  outcome: ActivityOutcome | undefined,
  translate: (key: string, options?: { object: string }) => string,
) {
  if (outcome && outcome !== "completed") {
    if (outcome === "waiting" && verb === "task wait") return translate("cliActivity.running.taskWait");
    return translate("cliActivity.outcome." + outcome);
  }
  const phase = outcome === "completed" ? "completed" : "running";
  const subject = verb && queries[verb];
  if (subject) return translate("cliActivity." + phase + ".get", { object: translate("cliActivity.objects." + subject) });
  const action = verb && actions[verb];
  if (action) return translate("cliActivity." + phase + "." + action);
  if (outcome === "completed") return translate("cliActivity.outcome.completed");
}

export function runtimeAction(runtime: RuntimeScope) {
  const { cap, resource } = runtime;
  if (resource.sourceRoute && resource.source) return "agentAccess.relay";
  if (resource.terminalAction === "open") return "agentAccess.openSharedTerminal";
  if (resource.terminalAction === "attach") return "agentAccess.attachSharedTerminal";
  if (resource.terminalAction === "close") return "agentAccess.terminalclose";
  if (resource.terminalAction === "stage") return "agentAccess.stageTerminalCommand";
  if (resource.terminalAction === "execute")
    return resource.input?.key ? "agentAccess.sendTerminalKey" : "agentAccess.executeTerminalCommand";
  if (resource.hostTest) return "testConnection";
  if (resource.workflow) return "commands:service.connect";
  if (resource.fileMutation) return "files:" + resource.fileMutation;
  if (cap === "canvas")
    return resource.portEdit
      ? "agentAccess.movePort"
      : "agentAccess.moveCard";
  if (cap === "localcanvas") return "agentAccess.moveLocalCard";
  if (cap === "develop") {
    return resource.workspace === false || resource.directoryGranted
      ? "agentAccess.openProjectSession"
      : "agentAccess.requestDirectory";
  }
  if (resource.externalListener) return "agentAccess.externalListener";
  if (resource.conflict) return "agentAccess.overwriteConflict";
  if (cap === "filewrite")
    return resource.expected
      ? "agentAccess.overwriteFile"
      : "agentAccess.createFile";
  if (cap === "fileread") {
    if (resource.localTarget)
      return resource.kindOfFileOp === "list" ? "agentAccess.listLocalDirectory" : "agentAccess.readLocalFile";
    if (resource.kindOfFileOp === "list") return "agentAccess.listDir";
  }
  if (cap === "filedelete" && resource.localTarget) return "agentAccess.deleteLocalFiles";
  return "agentAccess." + cap;
}
export function requestAction(request: Pending) {
  const { runtime, changes, inventory, loginSwitch } = request.summary ?? {};
  if (inventory) return "agentAccess." + inventory;
  if (loginSwitch) return "agentAccess.switchSshLogin";
  if (request.serviceConsent) return "agentAccess.openservice";
  if (request.project) return "agentAccess.requestDirectory";
  if (request.kind === "hosts") {
    if (request.adding) return "agentAccess.addDiscoveredHosts";
    if (request.readScope === "hosts") return "agentAccess.authorizeHostList";
    if (request.readScope === "logins") return "agentAccess.authorizeLoginList";
    if (request.readScope === "forwardStatus") return "agentAccess.authorizeForwardStatus";
    return "agentAccess.authorizeSshHost";
  }
  if (request.kind === "auth")
    return request.prompt?.fingerprint ? "agentAccess.fingerprintRequired" : "agentAccess.authenticationRequired";
  if (request.kind === "pair")
    return request.code ? "agentAccess.pair" : "agentAccess.connectCli";
  if (request.overwrite) return "agentAccess.overwriteConflict";
  if (request.extension) return "agentAccess.extend";
  if (runtime) return runtimeAction(runtime);
  if (changes?.delete) {
    if (changes.delete.kind === "host") return "agentAccess.deleteHostConfiguration";
    if (changes.delete.kind === "service") return "agentAccess.deleteServiceConfiguration";
    return "agentAccess.deleteForwardConfiguration";
  }
  if (request.risk === "danger" && request.taskId) return "agentAccess.filedelete";
  if (changes?.host && !changes.hostId) return "agentAccess.create";
  if (changes?.service && changes.forward) return "agentAccess.serviceForward";
  if (changes?.host) return "agentAccess.host";
  if (changes?.service) {
    if (!changes.service.id) return "agentAccess.createServiceConfiguration";
    if (changes.service.removeCommands?.length) return "agentAccess.deleteServiceCommands";
    return changes.service.commands?.length ? "agentAccess.servicecommands" : "agentAccess.service";
  }
  if (changes?.forward)
    return changes.forward.id ? "agentAccess.forward" : "agentAccess.createForwardConfiguration";
  return "agentAccess.saveConfiguration";
}
