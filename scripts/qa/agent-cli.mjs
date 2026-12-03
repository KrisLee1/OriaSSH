// Run after pnpm build. Both CLI profiles and the desktop workspace live in a temporary directory.
import { framebuffer } from "./vnc-workspace-rfb.mjs";
import { catalogDemo } from "./agent-cli-catalog.mjs";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import http from "node:http";
import { randomUUID } from "node:crypto";
import { spawn, spawnSync, execFileSync } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";

const windows = process.platform === "win32";
// Tauri treats an absolute Windows frontendDist as a file URL. Keep the
// embedded QA assets on the project drive and pass a relative filesystem path.
const tempRoot = windows ? path.resolve("outputs", "agent-cli") : os.tmpdir();
fs.mkdirSync(tempRoot, { recursive: true });
const temp = fs.mkdtempSync(path.join(tempRoot, "oria-agent-"));
const ui = path.join(temp, "ui"),
  empty = path.join(temp, "ssh_config");
const profile = path.join(temp, "data");
const env = {
  ...process.env,
  ORIASSH_TEST_DATA_DIR: profile,
  ORIASSH_TEST_SSH_CONFIG: empty,
  ORIASSH_AGENT_KEY_DIR: path.join(temp, "cli-identities", "profiles"),
};
delete env.ORIASSH_AGENT_NAME;
delete env.SSH_AUTH_SOCK;
const executable = windows ? ".exe" : "";
const posixRemote = !windows;
if (windows) env.WEBVIEW2_USER_DATA_FOLDER = path.join(temp, "webview");
const debug = path.resolve("src-tauri/target/debug");
let cli = path.join(debug, "oriassh" + executable);
const token = "/" + randomUUID();
const canvas = process.argv.includes("--canvas");
const transfers = process.argv.includes("--transfers");
const sftpServers = [];
const sftpPorts = [];
let themeDefinition, customTheme, featureOperation;
const demo = process.argv.includes("--activity-demo");
const observerOnly = process.argv.includes("--observer");
const catalog = observerOnly || process.argv.includes("--catalog-demo");
let healthPort, interrupted, shellFixture, shellPort, observedSession, desktopHistorySession;
const permissions = process.argv.includes("--permissions");
const layeredPermissions = process.argv.includes("--layered-permissions");
const serviceOpen = process.argv.includes("--service-open");
let savedDesktop;
const runtime = serviceOpen || layeredPermissions || demo || (catalog && !observerOnly) || process.argv.includes("--runtime");
const layeredProfile = "Layered-Policy-QA";
const devHost = "layered-dev";
const prodHost = "layered-prod";
const setupHost = "layered-setup";
const blockedLogin = randomUUID();
const isolatedLogin = (host) => "primary:" + host;
const layeredDownloads = path.join(fs.realpathSync(temp), "downloads");
const layeredLocalDirectory = path.join(fs.realpathSync(temp), "local-project");
const shellHome = path.join(fs.realpathSync(temp), "shell-home");
const layeredLocalDiagnostic = windows ? ["whoami"] : ["uname", "-s"];
const layeredLocalArgs = windows
  ? [process.execPath, "-e",
    "if (process.cwd() !== process.argv[3]) process.exit(10); process.stdout.write(process.argv.slice(1, 3).map(value => '[' + value + ']').join(''))",
    "--", "--json", 'local argv é "quoted"', layeredLocalDirectory]
  : ["/usr/bin/printf", "[%s][%s]", "--json", 'local argv é "quoted"'];
let discovery;
let fixtureReports;
let app,
  timer,
  plan,
  hostId,
  pair,
  second,
  fixture,
  runtimeId,
  ruleId,
  serviceId,
  cascadePort,
  readRoot,
  version,
  ptySession,
  ptyInput,
  ptyOpen;
let taskId, taskOp, linkedPty, reopenedTaskId;
let layeredTask, layeredDelete, layeredFirstId, layeredLocalSession;
const taskWait = (id, status = "completed") =>
  invoke("alpha", ["task", "wait", taskId, id], status).result;

function buildAndDownload(task, name, expected) {
  const run = (args, status, input) => invoke(layeredProfile, args, status, input);
  const waitTask = (args, input) => {
    const started = run(["task", ...args], "running", input);
    return run(["task", "wait", task, started.id], "completed").result;
  };
  let artifact;
  for (const action of ["build", "test"]) {
    const result = waitTask(["run", task, action, "--artifact", "generated"]);
    assert.equal(result.exitCode, 0);
    artifact = Buffer.from(result.artifact.data, "base64");
    assert.deepEqual(artifact, Buffer.from(expected));
  }
  assert.ok(!fs.existsSync(path.join(readRoot, "generated")));
  const remote = path.join(readRoot, name);
  waitTask(["write", task, remote, "--file", "-"], artifact);
  const download = run(["transfer", "download", devHost, remote, layeredDownloads, "--login", isolatedLogin(devHost)], "starting");
  const result = run(["operation", "wait", download.operationId], "completed");
  assert.equal(result.result.phase, "completed");
  assert.deepEqual(fs.readFileSync(path.join(layeredDownloads, name)), artifact);
}
let finish;
let completedStages = false;
const complete = new Promise((resolve) => {
  finish = resolve;
});
const waitingProcesses = new Set();
const pending = ["starting","running","connecting","waiting_for_input","waiting_for_access","waiting_for_pairing","waiting_for_auth","waiting_for_trust","waiting_for_transfer","waiting_for_approval"];
function fixtureBinary(built) {
  if (!windows) return built;
  const copy = path.join(temp, path.basename(built));
  fs.copyFileSync(built, copy);
  return copy;
}

async function fixtureReady(child, announcement) {
  const lines = createInterface({ input: child.stdout });
  const ready = async () => {
    for await (const line of lines) {
      const match = line.match(announcement);
      if (match) return match;
    }
    throw Error("Fixture exited before announcing " + announcement);
  };
  try {
    return await Promise.race([ready(), once(child, "error"), new Promise((_, reject) => {
      setTimeout(() => reject(Error("Fixture did not announce " + announcement)), 10000).unref();
    })]);
  } finally {
    lines.close();
  }
}

async function stopFixture(child) {
  if (!child.pid || child.exitCode !== null || child.signalCode) return;
  const exited = once(child, "exit");
  child.stdin.end("\n");
  const cleanup = setTimeout(() => child.kill(), 5000);
  try {
    await exited;
  } finally {
    clearTimeout(cleanup);
  }
}

async function terminate(child) {
  if (!child?.pid || child.exitCode !== null || child.signalCode) return;
  const exited = once(child, "exit");
  child.kill();
  await exited;
}
function invoke(profileName, args, expect, input) {
  const mode = pending.includes(expect) ? ["--no-wait"] : [];
  const child = spawnSync(cli, ["--profile", profileName, ...mode, ...args], {
    input: Buffer.isBuffer(input)
      ? input
      : input
        ? JSON.stringify(input)
        : undefined,
    env,
    encoding: "utf8",
    timeout: 12000,
  });
  if (child.error) throw child.error;
  const v = JSON.parse(child.stdout);
  assert.equal(v.status, expect, JSON.stringify(v));

  const failed = ["unknown","error","denied","expired","cancelled"];
  assert.equal(child.status, pending.includes(expect) ? 2 : failed.includes(expect) ? 1 : 0);
  return v;
}
// Keep the original CLI process alive while the native probe interacts with the desktop.
let waitingCommand;
async function startWaiting(args, expected, profileName = "alpha", stdin) {
  const child = spawn(cli, ["--profile", profileName, ...args], {env, stdio:[stdin === undefined ? "ignore" : "pipe","pipe","pipe"]});
  waitingProcesses.add(child);
  child.once("close", () => waitingProcesses.delete(child));
  if (stdin !== undefined) child.stdin.end(stdin);
  let output = "";
  child.stdout.setEncoding("utf8").on("data", chunk => { output += chunk; });
  const closed = once(child, "close");
  waitingCommand = async (status, exitCode) => {
    const [code] = await closed;
    const result = JSON.parse(output);
    assert.equal(code, exitCode, JSON.stringify(result));
    assert.equal(result.status, status);
    return result;
  };
  const lines = createInterface({ input: child.stderr });
  for await (const line of lines) {
    const progress = JSON.parse(line);
    if (progress.status === expected) {
      assert.equal(child.exitCode, null);
      assert.equal(output, "");
      return progress;
    }
  }
  throw Error("CLI exited before reaching " + expected);
}
const draft = {
  host: { name: "C007 fixture", user: "qa", address: "127.0.0.1" },
  service: { name: "Preview service", port: 8888 },
  forward: {
    name: "Preview route",
    kind: "L",
    bindAddress: "127.0.0.1",
    bindPort: 0,
    targetHost: "localhost",
    targetPort: 8888,
  },
};
const upload = (status, body, ...flags) =>
  invoke(
    "alpha",
    [
      "file",
      "write",
      hostId,
      readRoot + "/written.bin",
      "--file",
      "-",
      ...flags,
    ],
    status,
    Buffer.from(body),
  );
const waitUpload = (id, status) =>
  invoke("alpha", ["operation", "wait", id], status).result;
const waitFeature = (id) =>
  invoke("operator", ["operation", "wait", id], "completed").result;
async function stage(name) {
  switch (name) {
    case "serviceOpenRequest": {
      const inventory = invoke("default", ["--agent", "Service Open QA", "config", "list"], "ok");
      const host = inventory.hosts.find(item => item.name === "QA desktop");
      assert.ok(host);
      const service = inventory.services.find(item => item.name === "QA VNC" && item.hostId === host.id);
      assert.ok(service);
      const routes = inventory.forwards.filter(item => item.hostId === host.id && service.startForwardIds.includes(item.id));
      assert.equal(routes.length, 1);
      const call = ["--agent", "Service Open QA", "service", "open", service.id, "--via", routes[0].id, "--start-forward"];
      const receipt = invoke("default", call, "waiting_for_approval");
      runtimeId = receipt.operationId;
      return { id: runtimeId };
    }
    case "serviceOpenResult": {
      const call = (args, status) => invoke("default", ["--agent", "Service Open QA", ...args], status);
      const opened = call(["operation", "wait", runtimeId], "completed");
      assert.equal(opened.result.client, "oriassh");
      assert.equal(opened.result.protocol, "vnc");
      assert.equal(opened.result.serviceId, "qa-viewer");
      const listening = call(["forward", "status", "qa-vnc-rule"], "ok");
      assert.equal(listening.phase, "listening");
      cascadePort = listening.port;
      assert.equal(opened.result.url, "vnc://127.0.0.1:" + listening.port + "/");
      const repeated = call(["service", "open", "qa-viewer", "--start-forward"], "completed");
      assert.equal(repeated.result.url, opened.result.url);
      assert.equal(repeated.result.client, "oriassh");
      return {};
    }
    case "serviceOpenFrame":
      return { ready: savedDesktop.peers.some(peer => peer.ready) };
    case "serviceOpenDeleted": {
      const inventory = invoke("default", ["--agent", "Service Open QA", "config", "list"], "ok");
      assert.ok(!inventory.services.some(s => s.id === "qa-viewer"));
      assert.ok(!inventory.forwards.some(r => r.id === "qa-vnc-rule"));
      const listener = (await import("node:net")).createServer();
      listener.listen(cascadePort, "127.0.0.1");
      await once(listener, "listening");
      await new Promise(resolve => listener.close(resolve));
      return {};
    }
    case "layeredFixture":
      fs.mkdirSync(layeredDownloads);
      fs.mkdirSync(layeredLocalDirectory);
      return {
        port: draft.host.port, blockedLogin, profile: layeredProfile,
        downloads: layeredDownloads, localDirectory: layeredLocalDirectory,
        localDeleteTarget: path.join(layeredLocalDirectory, "empty"),
      };
    case "layeredRegister":
      return invoke(layeredProfile, ["capabilities"], "ok");
    case "layeredLocalDefault": {
      const current = invoke(layeredProfile, ["capabilities", "local"], "ok");
      assert.equal(current.target.access, "ask");
      const unshared = invoke(layeredProfile, ["file", "list", "local", layeredLocalDirectory], "error");
      assert.equal(unshared.code, "directory_required");
      return startWaiting(["exec", "local", "--", ...layeredLocalDiagnostic], "waiting_for_approval", layeredProfile);
    }
    case "layeredLocalDefaultRejected": {
      await waitingCommand("denied", 1);
      return startWaiting(["exec", "local", "--", ...layeredLocalDiagnostic], "waiting_for_approval", layeredProfile);
    }
    case "layeredLocalDefaultApproved": {
      const receipt = await waitingCommand("completed", 0);
      assert.equal(receipt.result.exitCode, 0);
      if (windows) assert.ok(receipt.result.stdout.data.trim());
      else assert.equal(receipt.result.stdout.data.trim(), os.type());
      assert.equal(invoke(layeredProfile, ["capabilities", "local"], "ok").target.access, "ask");
      return {};
    }
    case "layeredLocalFiles": {
      const run = (args, status = "completed", input) => invoke(layeredProfile, args, status, input);
      const original = path.join(layeredLocalDirectory, "versioned.txt");
      const renamed = path.join(layeredLocalDirectory, "renamed.txt");
      const initial = Buffer.from("initial");
      const updated = Buffer.from([0, 0xa1, 0xff, 0x0a]);
      const written = run(["file", "write", "local", original, "--file", "-"], "completed", initial);
      const read = run(["file", "read", "local", original]);
      assert.equal(read.result.version, written.result.version);
      assert.deepEqual(Buffer.from(read.result.data, "base64"), initial);
      if (windows) {
        const paged = path.join(layeredLocalDirectory, "Paged.bin");
        const contents = Buffer.alloc(1024 * 1024, 0x3d);
        fs.writeFileSync(paged, contents);
        const mixedCase = path.join(layeredLocalDirectory, "pAgEd.BIN");
        const input = fs.existsSync(mixedCase) ? mixedCase : paged;
        const start = performance.now();
        for (let offset = 0; offset < contents.length; offset += 32768) {
          const block = run(["file", "read", "local", input, "--offset", String(offset)]).result;
          const bytes = Buffer.from(block.data, "base64");
          assert.equal(block.offset, offset);
          assert.equal(bytes.length, 32768);
          assert.deepEqual(bytes, contents.subarray(offset, offset + bytes.length));
          assert.equal(block.nextOffset, offset + bytes.length === contents.length ? null : offset + bytes.length);
        }
        console.log("Local CLI 1 MiB paged read (ms)", Math.round(performance.now() - start));
        fs.unlinkSync(paged);
      }
      const overwrite = ["file", "write", "local", original, "--file", "-", "--overwrite", read.result.version];
      const changed = run(overwrite, "completed", updated);
      assert.notEqual(changed.result.version, read.result.version);
      const stale = run(overwrite, "error", Buffer.from("stale"));
      assert.equal(stale.result.code, "version_conflict");
      assert.deepEqual(fs.readFileSync(original), updated);
      run(["file", "mkdir", "local", path.join(layeredLocalDirectory, "empty")]);
      run(["file", "rename", "local", original, "renamed.txt"]);
      assert.deepEqual(fs.readFileSync(renamed), updated);
      assert.ok(!fs.existsSync(original));
      assert.deepEqual(run(["file", "list", "local", layeredLocalDirectory]).result.names.sort(), ["empty", "renamed.txt"]);
      const outside = run(["file", "list", "local", fs.realpathSync(temp)], "error");
      assert.equal(outside.code, "directory_required");
      return {};
    }
    case "layeredLocalDelete":
      return startWaiting(["file", "delete", "local",
        path.join(layeredLocalDirectory, "renamed.txt"), path.join(layeredLocalDirectory, "empty")],
        "waiting_for_approval", layeredProfile);
    case "layeredLocalDeleteApproved": {
      const receipt = await waitingCommand("completed", 0);
      assert.deepEqual(receipt.result.removed, ["renamed.txt", "empty"].map(name => path.join(layeredLocalDirectory, name)));
      assert.deepEqual(fs.readdirSync(layeredLocalDirectory), []);
      return {};
    }
    case "layeredLocalExec":
      return startWaiting(["exec", "local", "--cwd", layeredLocalDirectory, "--", ...layeredLocalArgs], "waiting_for_approval", layeredProfile);
    case "layeredLocalExecApproved": {
      const receipt = await waitingCommand("completed", 0);
      assert.deepEqual(receipt.result.stdout, { encoding: "utf8", data: '[--json][local argv é "quoted"]', truncated: false });
      assert.deepEqual(receipt.result.stderr, { encoding: "utf8", data: "", truncated: false });
      assert.equal(receipt.result.exitCode, 0);
      return {};
    }
    case "layeredLocalTerminalOpen": {
      const result = invoke(layeredProfile, ["terminal", "open", "local"], "ready");
      layeredLocalSession = result.result.sessionId;
      assert.ok(layeredLocalSession);
      return result.result;
    }
    case "layeredLocalTerminalStageManual": {
      const command = 'Write-Output ("OriaSSH" + " terminal OK")';
      const staged = invoke(layeredProfile, ["terminal", "send", layeredLocalSession, "--stdin"], "completed", Buffer.from(command));
      assert.equal(staged.result.staged, true);
      assert.equal(staged.result.sessionId, layeredLocalSession);
      return { command };
    }
    case "layeredLocalTerminalStage": {
      const run = (args, status = "completed", input) => invoke(layeredProfile, args, status, input);
      assert.ok(run(["terminal", "sessions"], "ok").items.some(it => it.sessionId === layeredLocalSession && it.local && it.agentAttached));
      const command = windows
        ? "$fixtureDir = '" + shellHome.replaceAll("'", "''") + "'; Set-Location -LiteralPath $fixtureDir -ErrorAction Stop; if ($PWD.ProviderPath -eq $fixtureDir) { Write-Output ('C007' + '-LOCAL-READY') }"
        : "printf '%s%s:%s:%s\\n' 'C007' '-LOCAL' \"$ZDOTDIR\" \"$PWD\"";
      const staged = run(["terminal", "send", layeredLocalSession, "--stdin"], "completed", Buffer.from(command));
      assert.equal(staged.result.staged, true);
      assert.equal(staged.result.sessionId, layeredLocalSession);
      return startWaiting(["terminal", "execute", layeredLocalSession], "waiting_for_approval", layeredProfile);
    }
    case "layeredLocalTerminalExecuted": {
      const submitted = await waitingCommand("completed", 0);
      assert.equal(submitted.result.sessionId, layeredLocalSession);
      assert.equal(submitted.result.submitted, true);
      const end = Date.now() + 7000;
      let output = "";
      while (Date.now() < end) {
        const result = invoke(layeredProfile, ["terminal", "read", layeredLocalSession], "ok");
        assert.equal(result.encoding, "base64");
        output = Buffer.from(result.data, "base64").toString();
        const expected = windows ? "C007-LOCAL-READY" : "C007-LOCAL:" + shellHome + ":" + shellHome;
        if (output.includes(expected)) return {};
        await new Promise(resolve => setTimeout(resolve, 100));
      }
      throw Error("Local terminal did not use its isolated startup and working directory. Replay: " + JSON.stringify(output.slice(-2400)));
    }
    case "layeredLocalPasteInput":
      return startWaiting(["terminal", "send", layeredLocalSession, "--execute", "--stdin"],
        "waiting_for_approval", layeredProfile,
        Buffer.from('$value = Read-Host ("C007" + "-PASTE-PROMPT"); Write-Output ("C007" + "-PASTE-RESULT=" + $value)'));
    case "layeredLocalPasteTurn":
      await waitingCommand("completed", 0);
      return startWaiting(["terminal", "request-input", layeredLocalSession], "waiting_for_input", layeredProfile);
    case "layeredLocalPastePending": {
      const state = invoke(layeredProfile, ["terminal", "status", layeredLocalSession], "ok");
      assert.equal(state.inputOwner, "desktop", "Pasting text must not submit the input turn");
      return {};
    }
    case "layeredLocalPasteComplete": {
      const submitted = await waitingCommand("completed", 0);
      assert.equal(submitted.result.sessionId, layeredLocalSession);
      const state = invoke(layeredProfile, ["terminal", "status", layeredLocalSession], "ok");
      assert.equal(state.inputOwner, "agent");
      for (let attempt = 0; attempt < 40; attempt++) {
        const result = invoke(layeredProfile, ["terminal", "read", layeredLocalSession], "ok");
        if (Buffer.from(result.data, "base64").toString().includes("C007-PASTE-RESULT=terminal-paste")) return {};
        await new Promise(resolve => setTimeout(resolve, 100));
      }
      throw Error("PowerShell did not receive the pasted input in its original session");
    }
    case "layeredLocalRevoked": {
      invoke(layeredProfile, ["terminal", "read", layeredLocalSession], "error");
      const current = invoke(layeredProfile, ["capabilities", "local"], "ok");
      assert.equal(current.target.access, "deny");
      assert.ok(!invoke(layeredProfile, ["terminal", "sessions"], "ok").items
        .some(item => item.sessionId === layeredLocalSession && item.agentAttached));
      const denied = invoke(layeredProfile, ["file", "list", "local", layeredLocalDirectory], "error");
      assert.equal(denied.code, "denied");
      return {};
    }
    case "layeredAuthenticate":
      return startWaiting(["exec", devHost, "--", "uname", "-s"], "waiting_for_auth", layeredProfile);
    case "layeredAuthenticated": {
      const receipt = await waitingCommand("completed", 0);
      assert.match(receipt.result.stdout.data, /^(Darwin|Linux|MINGW|MSYS)/);
      return {};
    }
    case "layeredRequestDirectory":
      return startWaiting(["task", "open", devHost, readRoot], "waiting_for_approval", layeredProfile);
    case "layeredDirectoryReady": {
      const { result } = await waitingCommand("ready", 0);
      invoke(layeredProfile, ["task", "end", result.taskId], "completed");
      return {};
    }
    case "layeredQuiet": {
      const run = (args, status = "completed", input) => invoke(layeredProfile, args, status, input);
      const base = run(["capabilities"], "ok");
      assert.equal(base.softwarePreset, "highRisk");
      assert.equal(base.sshPreset, "highRisk");
      const scoped = run(["capabilities", devHost, "--login", isolatedLogin(devHost)], "ok");
      assert.equal(scoped.target.login.id, isolatedLogin(devHost));
      const logins = run(["host", "logins", devHost], "ok");
      assert.equal(logins.currentLoginId, isolatedLogin(devHost));
      assert.deepEqual(logins.items.map(account => account.id), [isolatedLogin(devHost)]);
      if (posixRemote) {
        run(["file", "write", devHost, path.join(readRoot, "quiet.txt"), "--file", "-", "--login", isolatedLogin(devHost)], "completed", Buffer.from("quiet write"));
        assert.equal(fs.readFileSync(path.join(readRoot, "quiet.txt"), "utf8"), "quiet write");
      }
      return startWaiting(["exec", devHost, "--", "fixture-once", "--json", "--help"], "waiting_for_approval", layeredProfile);
    }
    case "layeredQuietApproved": {
      const receipt = await waitingCommand("error", 1);
      assert.equal(receipt.result.stdout.data, "once-ok");
      assert.equal(receipt.result.stderr.data, "once-error");
      return {};
    }
    case "layeredFixed": {
      const run = (args, status) => invoke(layeredProfile, args, status);
      const fixed = run(["exec", devHost, "--", "/usr/bin/printf", "fixed"], "completed").result;
      assert.equal(fixed.exitCode, 0);
      assert.equal(fixed.stdout.data, "fixed");
      const changed = run(["exec", devHost, "--", "/usr/bin/printf", "different"], "waiting_for_approval");
      run(["operation", "cancel", changed.operationId], "cancelled");
      return {};
    }
    case "layeredBuild": {
      const run = (args, status, input) => invoke(layeredProfile, args, status, input);
      const file = path.join(readRoot, "Makefile");
      const source = Buffer.from("build test:\n\t@echo 'isolated result' > generated\n");
      run(["file", "write", devHost, file, "--file", "-"], "completed", source);
      layeredTask = run(["task", "open", devHost, readRoot, "--login", isolatedLogin(devHost)], "ready").result.taskId;
      const session = run(["task", "status", layeredTask], "ok").task;
      assert.equal(session.remainingSeconds, null);
      const fixed = run(["task", "exec", layeredTask, "--", "/usr/bin/printf", "fixed"], "completed");
      assert.equal(fixed.result.stdout.data, "fixed");
      const pending = run(["task", "exec", layeredTask, "--", "/bin/pwd"], "waiting_for_approval");
      run(["operation", "cancel", pending.operationId], "cancelled");
      buildAndDownload(layeredTask, "regular-artifact.bin", "isolated result\n");
      return {};
    }
    case "layeredPrepareDelete": {
      const paths = ["remove-1.txt", "remove-2.txt"].map(name => path.join(readRoot, name));
      for (const filename of paths) fs.writeFileSync(filename, "delete fixture");
      layeredDelete = invoke(layeredProfile, ["task", "delete", layeredTask, ...paths], "running").id;
      return {};
    }
    case "layeredDeleteApproved": {
      invoke(layeredProfile, ["task", "wait", layeredTask, layeredDelete], "completed");
      for (const name of ["remove-1.txt", "remove-2.txt"]) {
        assert.ok(!fs.existsSync(path.join(readRoot, name)));
      }
      invoke(layeredProfile, ["task", "end", layeredTask], "completed");
      return {};
    }
    case "layeredTrusted": {
      const run = (args, status = "completed", input) => invoke(layeredProfile, args, status, input);
      const base = run(["capabilities"], "ok");
      assert.equal(base.softwarePreset, "highRisk");
      assert.equal(base.sshPreset, "full");
      const receipt = run(["exec", devHost, "--login", isolatedLogin(devHost), "--", "fixture-once", "--json", "--help"], "error");
      assert.equal(receipt.result.stdout.data, "once-ok");
      assert.equal(receipt.result.stderr.data, "once-error");
      assert.equal(receipt.result.exitCode, 7);
      if (!posixRemote) return {};
      run(["file", "rename", devHost, path.join(readRoot, "quiet.txt"), "trusted.txt"]);
      assert.equal(fs.readFileSync(path.join(readRoot, "trusted.txt"), "utf8"), "quiet write");
      const task = run(["task", "open", devHost, readRoot, "--login", isolatedLogin(devHost)], "ready").result.taskId;
      const file = path.join(readRoot, "Makefile");
      const read = run(["task", "read", task, file], "running");
      const { version } = run(["task", "wait", task, read.id], "completed").result;
      assert.ok(version);
      const source = Buffer.from("build test:\n\t@echo 'delegated result' > generated\n");
      const edit = run(["task", "write", task, file, "--file", "-", "--version", version], "running", source);
      run(["task", "wait", task, edit.id], "completed");
      buildAndDownload(task, "trusted-artifact.bin", "delegated result\n");
      run(["task", "end", task]);
      return {};
    }
    case "layeredPrecise": {
      const run = (args, status = "completed") => invoke(layeredProfile, args, status);
      const deny = args => assert.equal(run(args, "error").code, "denied");
      const prodPolicy = run(["capabilities", prodHost], "ok").target;
      assert.equal(prodPolicy.modes.query, "allow");
      assert.equal(prodPolicy.modes.execrisk, "deny");
      const devPolicy = run(["capabilities", devHost], "ok").target;
      assert.equal(devPolicy.sources.terminalopen, "account");
      assert.equal(devPolicy.sources.execrisk, "host");
      assert.equal(run(["exec", devHost, "--login", blockedLogin, "--", "uname", "-s"], "error").code, "account_not_allowed");
      deny(["exec", prodHost, "--", "fixture-once", "--json", "--help"]);
      deny(["terminal", "open", prodHost]);
      deny(["terminal", "open", devHost]);
      const result = run(["exec", devHost, "--", "fixture-once", "--json", "--help"], "error").result;
      assert.equal(result.stdout.data, "once-ok");
      return {};
    }
    case "layeredSshOnly": {
      assert.equal(invoke(layeredProfile, ["capabilities", "local"], "ok").target.access, "deny");
      const receipt = invoke(layeredProfile, ["exec", devHost, "--", "fixture-once", "--json", "--help"], "error");
      assert.equal(receipt.result.stdout.data, "once-ok");
      const config = invoke(layeredProfile, ["config", "preview", "--file", "-"], "error", {
        hostId: devHost, host: { name: "Denied rename" },
      });
      assert.equal(config.code, "denied");
      return {};
    }
    case "layeredFirstProject": {
      const receipt = await startWaiting(["task", "open", setupHost, readRoot, "--tool", "npm", "--minutes", "30"], "waiting_for_approval", layeredProfile);
      layeredFirstId = receipt.operationId;
      return receipt;
    }
    case "layeredFirstProjectCancel": {
      invoke(layeredProfile, ["operation", "cancel", layeredFirstId], "cancelled");
      const result = await waitingCommand("cancelled", 1);
      assert.equal(result.operationId, layeredFirstId);
      return {};
    }
    case "canvasRegister":
      return invoke("operator", ["capabilities"], "ok");
    case "canvasSetup": {
      const plan = invoke(
        "operator",
        ["config", "preview", "--file", "-"],
        "previewed",
        {
          host: {
            name: "Canvas layout QA",
            user: "qa",
            address: "127.0.0.1",
            appearance: {
              icon: { kind: "builtin", value: "database" },
              color: "#123456",
            },
          },
          service: { name: "Gitea", port: 27367 },
          forward: {
            name: "Remote edge",
            kind: "R",
            bindAddress: "127.0.0.1",
            bindPort: 27367,
            targetHost: "127.0.0.1",
            targetPort: 7897,
          },
        },
      );
      featureOperation = invoke(
        "operator",
        ["config", "apply", "--plan", plan.planId],
        "waiting_for_approval",
      ).operationId;
      return {};
    }
    case "canvasMove": {
      const created = waitFeature(featureOperation);
      hostId = created.hostId;
      ruleId = created.forwardId;
      serviceId = created.serviceId;

      const previous = invoke(
        "operator",
        ["canvas", "get", hostId],
        "completed",
      ).result;
      assert.equal(previous.host, hostId);
      featureOperation = invoke(
        "operator",
        ["canvas", "move", hostId, "-429.5", "61"],
        "waiting_for_approval",
      ).operationId;
      return { host: hostId };
    }
    case "canvasSaved": {
      const result = waitFeature(featureOperation);
      assert.equal(result.x, -429.5);
      assert.equal(result.y, 61);
      return { host: hostId };
    }
    case "localCard": {
      const previous = invoke(
        "operator",
        ["canvas", "local", "get"],
        "completed",
      ).result;
      assert.equal(typeof previous.x, "number");
      featureOperation = invoke(
        "operator",
        ["canvas", "local", "move", "31", "42"],
        "starting",
      ).operationId;
      return {};
    }
    case "localPort":
    case "hostPort": {
      waitFeature(featureOperation);
      const end = name === "localPort" ? "local" : "host";
      featureOperation = invoke(
        "operator",
        [
          "canvas",
          "port",
          "set",
          hostId,
          ruleId,
          end,
          end === "local" ? "bottom" : "left",
          "0.65",
        ],
        "starting",
      ).operationId;
      return {};
    }
    case "commandEdit": {
      waitFeature(featureOperation);
      const draft = {
        hostId,
        host: { appearance: { color: "#654321" } },
        forward: { id: ruleId, appearance: { color: "#345678" } },
        service: {
          id: serviceId,
          appearance: { color: "#67ad98" },
          commands: [
            {
              id: "qa-status",
              kind: "status",
              label: "OS",
              command: "uname -s",
              confirm: true,
              timeoutSecs: 15,
              successCodes: [0],
            },
          ],
        },
      };
      const plan = invoke(
        "operator",
        ["config", "preview", "--file", "-"],
        "previewed",
        draft,
      );
      featureOperation = invoke(
        "operator",
        ["config", "apply", "--plan", plan.planId],
        "waiting_for_approval",
      ).operationId;
      return {};
    }
    case "commandSaved": {
      waitFeature(featureOperation);
      const host = invoke("operator", ["host", "list"], "ok").items.find(
        (h) => h.id === hostId,
      );
      assert.deepEqual(host.appearance, {
        icon: { kind: "builtin", value: "database" },
        color: "#654321",
      });
      assert.deepEqual(
        invoke("operator", ["service", "list"], "ok").items[0].commandIds,
        ["qa-status"],
      );
      const service = invoke("operator", ["service", "list"], "ok").items[0];
      const forward = invoke("operator", ["forward", "list"], "ok").items[0];
      assert.equal(service.icon.value, "gitea");
      assert.equal(service.color, "#67ad98");
      assert.deepEqual(forward.icon, service.icon);
      assert.equal(forward.color, "#345678");
      return { service: serviceId };
    }
    case "templatePreview": {
      const input = JSON.parse(execFileSync(cli, ["service", "template", "draft", "dsh", "--host", hostId, "--port", "13081"], {env, encoding:"utf8"}));
      const plan = invoke("operator", ["config","preview","--file","-"], "previewed", input);
      const [start] = plan.summary.changes.service.commands;
      assert.equal(start.command, "'dsh' '--profile' 'web' '--host' '127.0.0.1' '--port' '13081'");
      await startWaiting(["config","apply","--plan",plan.planId], "waiting_for_approval", "operator");
      return {serviceId:plan.result.serviceId};
    }
    case "templateReplace": {
      const fields = JSON.parse(execFileSync(cli, ["service","template","draft","vnc","--host",hostId,"--service",serviceId], {env,encoding:"utf8"}));
      const plan = invoke("operator", ["config","preview","--file","-"], "previewed", fields);
      assert.equal(plan.summary.changes.service.port, 27367);
      assert.equal(plan.summary.changes.service.control.statusProbe.mode,"vncSessions");
      await startWaiting(["config","apply","--plan",plan.planId],"waiting_for_approval","operator");
      return {serviceId};
    }
    case "templateSaved":
      await waitingCommand("completed", 0);
      return {};
    case "dynamicLinks": {
      const create = draft => {
        const plan = invoke("operator", ["config", "preview", "--file", "-"], "previewed", {hostId, ...draft});
        return invoke("operator", ["config", "apply", "--plan", plan.planId], "completed").result;
      };
      const { forwardId } = create({forward: {kind:"D", name:"Local SOCKS QA", bindAddress:"127.0.0.1", bindPort:0, serviceId}});
      const second = create({service:{name:"Metrics QA", port:9090}});
      create({forward:{id:forwardId, serviceIds:[serviceId, second.serviceId]}});
      return {forwardId};
    }
    case "resetPort":
      featureOperation = invoke(
        "operator",
        ["canvas", "port", "reset", hostId, ruleId, "host"],
        "starting",
      ).operationId;
      return {};
    case "resetSaved":
      assert.equal(waitFeature(featureOperation).placement, null);
      return {};
    case "canvasRead":
      assert.deepEqual(invoke("operator", ["config", "list"], "ok").hosts, [
        { id: hostId, name: "Canvas layout QA" },
      ]);
      assert.deepEqual(invoke("operator", ["host", "list"], "ok").items, []);
      assert.deepEqual(invoke("operator", ["canvas", "list"], "ok").cards, [
        {
          id: hostId,
          name: "Canvas layout QA",
          forwards: [{ id: ruleId, name: "Remote edge" }],
        },
      ]);
      assert.equal(
        invoke("operator", ["canvas", "local", "get"], "completed").result.y,
        42,
      );
      for (const end of ["local", "host"]) {
        assert.deepEqual(
          invoke(
            "operator",
            ["canvas", "port", "get", hostId, ruleId, end],
            "completed",
          ).result.placement,
          { side: end === "local" ? "bottom" : "left", offset: 0.65 },
        );
      }
      assert.equal(
        invoke("operator", ["canvas", "get", hostId], "completed").result.x,
        -429.5,
      );
      return {};
    case "canvasDenied":
      assert.equal(invoke("operator", ["canvas", "list"], "ok").cards[0].id, hostId);
      assert.equal(invoke(
          "operator",
          ["canvas", "port", "get", hostId, ruleId, "local"],
          "completed",
        ).result.placement.side, "bottom");
      assert.equal(
        invoke("operator", ["canvas", "move", hostId, "10", "20"], "error")
          .code,
        "denied",
      );
      return {};
    case "canvasReadDenied":
      assert.equal(invoke("operator", ["canvas", "list"], "error").code, "denied");
      return {};
    case "catalogFixtures":
      return { ports: observerOnly ? [shellPort] : [draft.host.port, ...sftpPorts, shellPort], readRoot, temp, observerOnly };
    case "catalogRegister":
      return invoke("tour", ["capabilities"], "ok");
    case "catalogLoginList":
      return startWaiting(["host", "logins", "qa-shell"], "waiting_for_approval", "tour");
    case "catalogLoginListDone": {
      const choices = await waitingCommand("ok", 0);
      assert.equal(choices.currentLoginId, "primary:qa-shell");
      assert.ok(choices.items.some(item => item.user === "root"));
      return {};
    }
    case "catalogLoginSwitch":
      return startWaiting(["host", "use-login", "qa-shell", "8573c03b-7283-4030-ba32-e1956fbba1d9"], "waiting_for_approval", "tour");
    case "catalogLoginSwitchDone":
      return waitingCommand("completed", 0);
    case "catalogInspectRoot": {
      const choices = invoke("tour", ["host", "logins", "qa-shell"], "ok");
      assert.equal(choices.currentLoginId, "8573c03b-7283-4030-ba32-e1956fbba1d9");
      return {};
    }
    case "catalogLoginBack":
      return startWaiting(["host", "use-login", "qa-shell", "primary:qa-shell"], "waiting_for_approval", "tour");
    case "catalogLoginBackDone": {
      const result = await waitingCommand("completed", 0);
      assert.equal(result.result.login.user, "tester");
      return {};
    }
    case "catalogLoginTerminal":
      return startWaiting(["terminal", "open", "qa-shell"], "waiting_for_approval", "tour");
    case "catalogLoginTerminalDenied":
      return waitingCommand("denied", 1);
    case "catalogSingleHistory":
    case "catalogSplitHistory": {
      const split = name === "catalogSplitHistory";
      const {panes} = invoke("tour",["terminal","history","--query","qa-history","--limit","1"],"ok");
      assert.equal(panes.length,split ? 2 : 1);
      const remote = panes.find(p=>p.hostId==="qa-shell");
      desktopHistorySession = remote.sessionId;
      assert.equal(remote.items[0].command,"echo qa-history-one");
      assert.ok(remote.items[0].output.includes("qa-history-one"));
      assert.equal(remote.hasMore,true);
      const next = invoke("tour",["terminal","history","--session",remote.sessionId,"--after",String(remote.next),"--query","qa-history"],"ok");
      assert.equal(next.panes[0].items[0].command,"echo qa-history-two");
      if(split) assert.equal(panes.find(p=>!p.hostId).items[0].command,"echo qa-history-local");
      return {};
    }
    case "catalogDelegated": {
      const list = invoke("tour",["terminal","sessions"],"ok");
      const sessionId = desktopHistorySession;
      assert.ok(list.items.some(item => item.sessionId === sessionId && item.hostId === "qa-shell"));
      assert.equal(invoke("tour",["terminal","open","qa-shell"],"ready").result.sessionId,sessionId);
      invoke("tour",["terminal","send",sessionId,"--execute", "--stdin"],"completed",Buffer.from("echo delegated-original-pty"));
      return {sessionId};
    }
    case "catalogShellOpen":
      observedSession = invoke("tour", ["terminal", "open", "qa-shell"], "ready").result.sessionId;
      return { session: observedSession };
    case "catalogStage":
    case "catalogStageForUser": {
      const marker = name === "catalogStage" ? "qa-staged-only" : "qa-inline-run";
      const staged = invoke("tour", ["terminal", "send", observedSession, "--stdin"], "completed", Buffer.from(`echo ${marker}`));
      assert.equal(staged.result.staged, true);
      const page = invoke("tour", ["terminal", "read", observedSession], "ok");
      assert.ok(!Buffer.from(page.data, "base64").toString().includes(marker));
      return staged.result;
    }
    case "catalogStageResult": {
      const page = invoke("tour", ["terminal", "read", observedSession], "ok");
      const output = Buffer.from(page.data, "base64").toString();
      assert.match(output, /\nqa-inline-edited\r?\n/);
      assert.ok(!output.includes("qa-inline-run"));
      assert.ok(!output.includes("qa-staged-only"));
      return {};
    }
    case "catalogReattach": {
      const ready = invoke("tour", ["terminal", "attach", observedSession], "ready");
      assert.equal(ready.result.sessionId, observedSession);
      return {};
    }
    case "catalogShellLine":
      return invoke("tour", ["terminal", "send", observedSession, "--execute", "--stdin"], "completed", Buffer.from("echo observer-output"));
    case "catalogActivityForwards":
      return invoke("tour", ["forward", "list"], "ok");
    case "catalogActivityLayout":
      return invoke("tour", ["canvas", "local", "move", "12", "34"], "completed");
    case "catalogActivityFailure":
      return invoke("tour", ["terminal", "history", "--limit", "0"], "error");
    case "catalogFastHelp":
      execFileSync(cli, ["--profile", "tour", "help"], { env });
      return {};
    case "catalogShellRead":
      return invoke("tour", ["terminal", "read", observedSession], "ok");
    case "catalogShellFullscreen":
      return invoke("tour", ["terminal", "send", observedSession, "--execute", "--stdin"], "completed",
        Buffer.from(String.raw`printf '\033[?1049h'; read -r answer; printf '\033[?1049l'`));
    case "catalogRequestInput":
      return startWaiting(["terminal", "request-input", observedSession], "waiting_for_input", "tour");
    case "catalogRequestKey":
      return startWaiting(["terminal", "request-input", observedSession, "--finish", "key"], "waiting_for_input", "tour");
    case "catalogInputCancelled":
      return waitingCommand("cancelled", 1);
    case "catalogPasswordSubmitted":
    case "catalogInputSubmitted": {
      const receipt = await waitingCommand("completed", 0);
      assert.equal(receipt.result.sessionId, observedSession);
      assert.deepEqual(receipt.result, name === "catalogPasswordSubmitted" ? { sessionId: observedSession, submitted: true } : { sessionId: observedSession });
      return {};
    }
    case "catalogReadChoice":
      return invoke("tour", ["terminal","send",observedSession,"--execute", "--stdin"], "completed",
        Buffer.from('read -rsn1 -p "Choose y/n: " choice; echo "choice=$choice"'));
    case "catalogCheckChoice": {
      const page = invoke("tour", ["terminal","read",observedSession], "ok");
      assert.ok(Buffer.from(page.data, "base64").toString().includes("choice=y"));
      return {};
    }
    case "catalogHumanOwnsInput": {
      const result = invoke("tour", ["terminal", "read", observedSession], "ok");
      assert.equal(result.inputOwner, "desktop");
      assert.equal(invoke("tour", ["terminal", "key", observedSession, "enter"], "error").code, "desktop_input_active");
      return {};
    }
    case "catalogHiddenPrompt":
      assert.equal(invoke("tour", ["terminal", "read", observedSession], "ok").inputOwner, "agent");
      invoke("tour", ["terminal", "send", observedSession, "--execute", "--stdin"], "completed",
        Buffer.from("function sudo { read -rs -p '[sudo] password for tester: ' sample; echo; }"));
      return startWaiting(["terminal", "send", observedSession, "--execute", "--stdin"], "waiting_for_input", "tour", "sudo -v");
    case "catalogVerifySharedInput": {
      invoke("tour", ["terminal", "send", observedSession, "--execute", "--stdin"], "completed",
        Buffer.from('printf "%s:%s:%s\\n" "$answer" "${#sample}" continued; unset sample'));
      for (let attempt = 0; attempt < 50; attempt++) {
        const page = invoke("tour", ["terminal", "read", observedSession], "ok");
        const output = Buffer.from(page.data, "base64").toString();
        assert.equal(page.inputOwner, "agent");
        assert.ok(!output.includes("fixture-private-value"), "Hidden input appeared in CLI replay");
        if (output.includes("menu-choice:21:continued")) return {};
        await new Promise(resolve => setTimeout(resolve, 100));
      }
      throw Error("Agent did not read the result on the original PTY");
    }
    case "catalogRun":
      return catalogDemo({cli, env, temp, readRoot, healthPort});
    case "catalogInterrupt":
      interrupted = spawn(cli, ["--profile","tour","icon","set","--file","-"], {env,stdio:["pipe","ignore","ignore"]});
      return {};
    case "catalogKill": {
      const closed = once(interrupted, "exit");
      interrupted.kill();
      await closed;
      return {};
    }
    case "transferFixtures":
      return { ports: sftpPorts };
    case "transferRegister":
      invoke("operator",["capabilities"],"ok");
      return {};
    case "transferSetup": {
      const listed = invoke("operator", ["host", "list"], "ok").items;
      assert.equal(listed.length, 2);
      const source = path.join(temp, "Artifacts", "Nested");
      fs.mkdirSync(source, { recursive: true });
      fs.mkdirSync(path.join(temp, "Received"));
      fs.writeFileSync(
        path.join(source, "sample.bin"),
        Buffer.alloc(320000, 0xab),
      );
      return {};
    }
    case "themeList": {
      const read = (args) =>
        invoke("operator", ["theme", ...args], "completed").result;
      const catalog = read(["list"]);
      const activeTheme = read(["show", catalog.active]).theme;
      themeDefinition = JSON.parse(execFileSync(cli, ["theme","template"], {env, encoding:"utf8"}));
      assert.deepEqual(themeDefinition.contract, activeTheme.contract);
      themeDefinition.modes.light["color.primary"] = "#31526b";
      featureOperation = invoke(
        "operator",
        ["theme", "create", "--name", "QA Ocean", "--file", "-"],
        "waiting_for_approval",
        themeDefinition,
      ).operationId;
      return {};
    }
    case "themeSwitch": {
      customTheme = waitFeature(featureOperation).id;
      featureOperation = invoke(
        "operator",
        ["theme", "use", customTheme],
        "waiting_for_approval",
      ).operationId;
      return {};
    }
    case "uploadDirectory":
      assert.equal(waitFeature(featureOperation).active, customTheme);
      featureOperation = invoke(
        "operator",
        ["transfer", "upload", "qa-source", path.join(temp, "Artifacts"), "/"],
        "waiting_for_approval",
      ).operationId;
      return { id: featureOperation };
    case "relayDirectory":
      assert.equal(waitFeature(featureOperation).phase, "completed");
      featureOperation = invoke(
        "operator",
        ["transfer", "between", "qa-source", "/Artifacts", "qa-target", "/"],
        "waiting_for_approval",
      ).operationId;
      return { id: featureOperation };
    case "downloadDirectory":
      assert.equal(waitFeature(featureOperation).phase, "completed");
      featureOperation = invoke(
        "operator",
        [
          "transfer",
          "download",
          "qa-target",
          "/Artifacts",
          path.join(temp, "Received"),
        ],
        "waiting_for_approval",
      ).operationId;
      return { id: featureOperation };
    case "queueControl": {
      const local = path.join(temp, "cancel.bin");
      fs.writeFileSync(local, Buffer.alloc(512000, 7));
      featureOperation = invoke(
        "operator",
        ["transfer", "upload", "qa-source", local, "/"],
        "waiting_for_approval",
      ).operationId;
      return { id: featureOperation };
    }
    case "protectedDownload": {
      const dest = path.join(env.ORIASSH_AGENT_KEY_DIR, "download-test");
      fs.mkdirSync(dest);
      const receipt = invoke("operator", ["transfer", "download", "qa-target", "/Artifacts", dest], "waiting_for_approval");
      featureOperation = receipt.operationId;
      return { id: receipt.operationId };
    }
    case "protectedDownloadResult": {
      const receipt = invoke("operator", ["operation","wait", featureOperation], "error");
      assert.equal(receipt.result.code, "protected_workspace");
      assert.deepEqual(fs.readdirSync(path.join(env.ORIASSH_AGENT_KEY_DIR, "download-test")), []);
      return {};
    }
    case "queueTransferPause": {
      const local = path.join(temp, "pause-resume.bin");
      fs.writeFileSync(local, Buffer.alloc(1024 * 1024, 7));
      featureOperation = invoke("operator", ["transfer", "upload", "qa-source", local, "/"],
        "waiting_for_approval").operationId;
      return { id: featureOperation };
    }
    case "queuePauseRequested": {
      invoke("operator", ["transfer", "pause", featureOperation], "ok");
      return {};
    }
    case "queueResumed":
      invoke("operator", ["transfer", "resume", featureOperation], "ok");
      assert.equal(waitFeature(featureOperation).phase, "completed");
      return {};
    case "queueCancelled":
      assert.equal(
        invoke("operator", ["operation", "wait", featureOperation], "cancelled")
          .result.phase,
        "cancelled",
      );
      return {};
    case "roundtrip":
      assert.equal(waitFeature(featureOperation).phase, "completed");
      assert.deepEqual(
        fs.readFileSync(
          path.join(temp, "Received", "Artifacts", "Nested", "sample.bin"),
        ),
        Buffer.alloc(320000, 0xab),
      );
      return {};
    case "direct": {
      for (const name of ["Studio", "Builder"]) {
        const first = invoke("default", ["--agent", name, "host", "list"], "ok");
        assert.deepEqual(first.items, []);
        assert.match(first.avatarSuggestion, /Optional:.*SVG.*help icon/);
        const next = invoke("default", ["--agent", name, "capabilities"], "ok");
        assert.equal(next.name, name);
        assert.equal(next.avatarSuggestion, undefined);
      }
      const icon = Buffer.from(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#287bc0"/></svg>',
      );
      invoke(
        "default",
        ["--agent", "Studio", "icon", "set", "--file", "-"],
        "ok",
        icon,
      );
      const invalid = invoke(
        "default",
        ["--agent", "Studio", "icon", "set", "--file", "-"],
        "error",
        Buffer.from('<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>'),
      );
      assert.equal(invalid.code, "invalid_agent_icon");
      return {};
    }
    case "directCreate": {
      const planId = invoke(
        "default",
        ["--agent", "Studio", "config", "preview", "--file", "-"],
        "previewed",
        draft,
      ).planId;
      return invoke(
        "default",
        ["--agent", "Studio", "config", "apply", "--plan", planId],
        "waiting_for_approval",
      );
    }
    case "pair":
      pair = invoke("alpha", ["host", "list"], "waiting_for_access");
      assert.match(pair.avatarSuggestion, /Optional:/);
      {
        const pending = invoke("alpha", ["capabilities"], "waiting_for_access");
        assert.equal(pending.operationId, pair.operationId);
        assert.equal(pending.avatarSuggestion, undefined);
      }
      const progress = await startWaiting(["capabilities"], "waiting_for_access");
      assert.equal(progress.operationId, pair.operationId);
      return pair;
    case "second":
      second = invoke(
        "beta",
        ["pair", "--name", "QA Beta"],
        "waiting_for_pairing",
      );
      assert.match(second.avatarSuggestion, /Optional:/);
      return second;
    case "cancelSecond":
      return invoke(
        "beta",
        ["operation", "cancel", second.operationId],
        "cancelled",
      );
    case "paired":
      assert.equal((await waitingCommand("ok", 0)).name, "alpha");
      assert.deepEqual(invoke("alpha", ["host", "list"], "ok").items, []);
      return invoke(
        "alpha",
        ["operation", "status", pair.operationId],
        "paired",
      );
    case "request": {
      plan = invoke(
        "alpha",
        ["config", "preview", "--file", "-"],
        "previewed",
        draft,
      ).planId;
      return startWaiting(["config", "apply", "--plan", plan], "waiting_for_approval");
    }
    case "completed": {
      const done = invoke("alpha", ["operation", "wait", plan], "completed");
      assert.deepEqual(await waitingCommand("completed", 0), done);
      hostId = done.result.hostId;
      assert.deepEqual(
        invoke("alpha", ["config", "apply", "--plan", plan], "completed"),
        done,
      );
      return done;
    }
    case "visible":
      assert.equal(invoke("alpha", ["host", "list"], "ok").items[0].id, hostId);
      return {};
    case "protocolDraft": {
      serviceId = invoke("alpha", ["service", "list"], "ok").items[0].id;
      ruleId = invoke("alpha", ["forward", "list"], "ok").items[0].id;
      const status = invoke("alpha", ["forward", "status", ruleId], "ok");
      assert.equal(status.openServiceButton.visible, false);
      assert.equal(status.openServiceButton.reason, "service_protocol_required");
      const preview = invoke("alpha", ["config", "preview", "--file", "-"], "previewed", {
        hostId,
        service: { id: serviceId, directProtocol: "https" },
        forward: { id: ruleId, serviceProtocol: "http" },
      });
      return startWaiting(["config", "apply", "--plan", preview.planId], "waiting_for_approval");
    }
    case "protocolApplied": {
      const { result } = await waitingCommand("completed", 0);
      assert.equal(result.directProtocol, "https");
      assert.equal(result.serviceProtocol, "http");
      const status = invoke("alpha", ["forward", "status", ruleId], "ok");
      assert.equal(status.openServiceButton.visible, true);
      assert.equal(status.openServiceButton.reason, "forward_not_listening");
      return {};
    }
    case "rename": {
      plan = invoke(
        "alpha",
        ["config", "preview", "--file", "-"],
        "previewed",
        { hostId, host: { name: "Renamed fixture" } },
      ).planId;
      return startWaiting(["config", "apply", "--plan", plan], "waiting_for_approval");
    }
    case "denied":
      await waitingCommand("denied", 1);
      return invoke("alpha", ["operation", "status", plan], "denied");
    case "renamed":
      await waitingCommand("completed", 0);
      return invoke("alpha", ["operation", "status", plan], "completed");
    case "runForward":
    case "savedForward":
      ruleId = invoke("alpha", ["forward", "list"], "ok").items[0].id;
      runtimeId = (await startWaiting(["forward", "start", ruleId],
        name === "runForward" ? "waiting_for_approval" : "starting")).operationId;
      return { id: runtimeId };
    case "credentialPrompt":
      assert.equal(
        invoke("alpha", ["operation", "status", runtimeId], "waiting_for_auth")
          .operationId,
        runtimeId,
      );
      return {};
    case "fixtureInput":
      return {
        value: fs
          .readFileSync("src-tauri/tests/common/service_server.rs", "utf8")
          .match(/password == "([^"]+)"/)[1],
      };
    case "trustPrompt":
      return invoke(
        "alpha",
        ["operation", "status", runtimeId],
        "waiting_for_trust",
      );
    case "listening": {
      assert.equal((await waitingCommand("completed", 0)).operationId, runtimeId);
      const result = invoke(
        "alpha",
        ["operation", "wait", runtimeId],
        "completed",
      ).result;
      const live = invoke("alpha",["forward","status",ruleId],"ok");
      assert.equal(live.phase,"listening");
      assert.equal(live.port,result.port);
      assert.equal(result.address, "127.0.0.1");
      const response = await fetch(
        "http://127.0.0.1:" + result.port + "/fixture",
        { signal: AbortSignal.timeout(4000) },
      );
      assert.equal(await response.text(), "agent loopback verified");
      return invoke("alpha", ["forward", "stop", ruleId], "completed");
    }
    case "firstOsQuery":
      return startWaiting(["exec", hostId, "--", "uname", "-s"], "waiting_for_access", "os-probe");
    case "osQueryDone": {
      const receipt = await waitingCommand("completed", 0);
      assert.match(receipt.result.stdout.data, /^(Darwin|Linux|MINGW|MSYS)/);
      return {id:receipt.operationId};
    }
    case "authorizedOsQuery": {
      const receipt = invoke("os-probe", ["exec", hostId, "--", "uname", "-s"], "completed");
      assert.match(receipt.result.stdout.data, /^(Darwin|Linux|MINGW|MSYS)/);
      return {};
    }
    case "agentHostTest": {
      const receipt = invoke("os-probe", ["host", "test", hostId], "completed");
      assert.equal(receipt.result.phase, "connected");
      assert.equal(receipt.result.route.at(-1).hostId, hostId);
      assert.equal(receipt.result.route.at(-1).address, "127.0.0.1");
      return {};
    }
    case "agentFileMkdir": {
      const directory = path.join(readRoot, "agent-new-folder");
      const receipt = invoke("alpha", ["file", "mkdir", hostId, directory], "completed");
      assert.equal(receipt.result.path, directory);
      assert.ok(fs.statSync(directory).isDirectory());
      return {};
    }
    case "agentFileRename": {
      const directory = path.join(readRoot, "agent-new-folder");
      fs.writeFileSync(path.join(directory, "before.txt"), "rename fixture");
      return startWaiting(["file", "rename", hostId, path.join(directory, "before.txt"), "after.txt"],
        "waiting_for_approval");
    }
    case "agentFileRenamed": {
      const result = (await waitingCommand("completed", 0)).result;
      assert.equal(result.renamedTo, "after.txt");
      const directory = path.join(readRoot, "agent-new-folder");
      assert.equal(fs.readFileSync(path.join(directory, "after.txt"), "utf8"), "rename fixture");
      assert.equal(fs.existsSync(path.join(directory, "before.txt")), false);
      return {};
    }
    case "osQueryWithoutOutput": {
      const receipt = invoke("os-probe", ["exec", hostId, "--", "uname", "-s"], "completed");
      assert.equal(receipt.result.exitCode, 0);
      assert.match(receipt.result.stdout.data, /^(Darwin|Linux|MINGW|MSYS)/);
      assert.equal(receipt.result.stderr.data, "");
      return {};
    }
    case "scopeRegister":
      return invoke("scope", ["capabilities"], "waiting_for_access");
    case "scopeStart":
      runtimeId = invoke("scope", ["forward", "start", ruleId], "waiting_for_approval").operationId;
      return { id: runtimeId };
    case "scopeListening": {
      const done = invoke("scope", ["operation", "wait", runtimeId], "completed");
      const status = invoke("scope", ["forward", "status", ruleId], "ok");
      assert.equal(done.operationId, runtimeId);
      assert.equal(status.phase, "listening");
      assert.equal(status.port, done.result.port);
      const response = await fetch("http://127.0.0.1:" + status.port + "/fixture", {signal: AbortSignal.timeout(4000)});
      assert.equal(await response.text(), "agent loopback verified");
      return invoke("scope", ["forward", "stop", ruleId], "completed");
    }
    case "runService":
      serviceId = invoke("alpha", ["service", "list"], "ok").items[0].id;
      runtimeId = invoke(
        "alpha",
        [
          "service",
          "run",
          serviceId,
          "--host",
          hostId,
          "--action",
          "qa-status",
        ],
        "waiting_for_approval",
      ).operationId;
      return { id: runtimeId };
    case "agentServiceConnect": {
      serviceId = invoke("alpha", ["service", "list"], "ok").items[0].id;
      return startWaiting(["service", "connect", serviceId, "--via", ruleId], "waiting_for_approval");
    }
    case "agentServiceConnected": {
      const receipt = await waitingCommand("completed", 0);
      assert.equal(receipt.result.forwardId, ruleId);
      assert.equal(receipt.result.forwardCreated, true);
      const status = invoke("alpha", ["forward", "status", ruleId], "ok");
      assert.equal(status.phase, "listening");
      assert.equal(await (await fetch("http://127.0.0.1:" + status.port + "/fixture",
        {signal: AbortSignal.timeout(4000)})).text(), "agent loopback verified");
      invoke("alpha", ["forward", "stop", ruleId], "completed");
      const restarted = invoke("alpha", ["forward", "start", ruleId], "completed");
      assert.notEqual(restarted.operationId, receipt.operationId);
      const stopped = invoke("alpha", ["forward", "stop", ruleId], "completed");
      assert.equal(stopped.result.startOperationId, restarted.operationId);
      assert.equal(invoke("alpha", ["forward", "status", ruleId], "ok").phase, "stopped");
      return {};
    }
    case "agentPresetTerminal":
      return startWaiting(["service", "run", serviceId, "--host", hostId, "--action", "qa-terminal"],
        "waiting_for_approval");
    case "agentPresetReady": {
      const { result } = await waitingCommand("ready", 0);
      ptySession = result.sessionId;
      return result;
    }
    case "agentCloseTerminal":
      return startWaiting(["terminal", "close", ptySession], "waiting_for_approval");
    case "agentClosedTerminal": {
      const { result } = await waitingCommand("completed", 0);
      assert.equal(result.sessionId, ptySession);
      return {};
    }
    case "serviceDone": {
      const done = invoke(
        "alpha",
        ["operation", "wait", runtimeId],
        "completed",
      );
      assert.equal(done.result.submitted, true);
      assert.equal(done.result.exitCode, 0);
      return {};
    }
    case "cascadePreview": {
      const status = invoke("alpha", ["forward","status",ruleId], "ok");
      assert.equal(status.phase, "listening");
      cascadePort = status.port;
      const response = await fetch("http://127.0.0.1:" + cascadePort + "/fixture", {signal: AbortSignal.timeout(4000)});
      assert.equal(await response.text(), "agent loopback verified");
      const draft = {hostId, delete: {kind: "service", id: serviceId}};
      const preview = invoke("alpha", ["config","preview","--file","-"], "previewed", draft);
      assert.deepEqual(preview.result.deletedForwardIds, [ruleId]);
      return startWaiting(["config","apply","--plan",preview.planId], "waiting_for_approval");
    }
    case "cascadeDone": {
      const done = await waitingCommand("completed", 0);
      assert.equal(done.result.deletedId, serviceId);
      assert.deepEqual(done.result.deletedForwardIds, [ruleId]);
      const listener = (await import("node:net")).createServer();
      listener.listen(cascadePort, "127.0.0.1");
      await once(listener, "listening");
      await new Promise(resolve => listener.close(resolve));
      return {};
    }
    case "root":
      return { readRoot };
    case "approveFileDirectory":
      return startWaiting(["task", "open", hostId, readRoot], "waiting_for_approval");
    case "fileDirectoryReady": {
      const opened = await waitingCommand("ready", 0);
      invoke("alpha", ["task", "end", opened.result.taskId], "completed");
      return {};
    }
    case "phase3Files": {
      const file = (kind, path, offset = 0) =>
        invoke(
          "alpha",
          ["file", kind, hostId, path, "--offset", String(offset)],
          "starting",
        ).operationId;
      const result = (id, expect = "completed") =>
        invoke("alpha", ["operation", "wait", id], expect).result;
      assert.deepEqual(result(file("list", readRoot)).names.sort(), [
        "link",
        "report.bin",
      ]);
      const first = file("read", readRoot + "/report.bin");
      const block = result(first);
      assert.equal(block.nextOffset, 32768);
      assert.deepEqual(
        Buffer.from(block.data, "base64"),
        Buffer.alloc(32768, 254),
      );
      const last = file("read", readRoot + "/report.bin", block.nextOffset);
      assert.equal(result(last).nextOffset, null);
      assert.deepEqual(
        execFileSync(
          cli,
          ["--profile", "alpha", "operation", "status", last, "--raw"],
          { env },
        ),
        Buffer.from([254, 254]),
      );
      assert.equal(
        result(file("read", readRoot + "/link"), "error").code,
        "file_unavailable",
      );
      assert.equal(
        invoke(
          "alpha",
          ["file", "read", hostId, readRoot + "/../outside"],
          "error",
        ).code,
        "invalid_path",
      );
      const outside = invoke("alpha", ["file", "read", hostId, readRoot + "-other/secret"], "waiting_for_approval");
      invoke("alpha", ["operation", "cancel", outside.operationId], "cancelled");
      assert.equal(
        invoke("alpha", ["exec", hostId, "--", "fixture-once"], "error").code,
        "denied",
      );
      return {};
    }
    case "readOnly":
      assert.equal(upload("error", [0, 255]).code, "denied");
      return {};
    case "writeNew": {
      assert.deepEqual(
        invoke("alpha", ["host", "list"], "ok").items[0].writeDirectories,
        [readRoot],
      );
      const bytes = Buffer.from([0, 255, 1, 254]);
      assert.equal(
        waitUpload(upload("starting", bytes).operationId, "completed")
          .bytesWritten,
        bytes.length,
      );
      assert.deepEqual(
        fs.readFileSync(path.join(readRoot, "written.bin")),
        bytes,
      );
      const conflict = waitUpload(upload("starting", []).operationId, "error");
      assert.equal(conflict.code, "file_exists");
      version = conflict.version;
      assert.match(version, /^[a-f0-9]{64}$/);
      const link = invoke(
        "alpha",
        ["file", "write", hostId, readRoot + "/link", "--file", "-"],
        "starting",
        bytes,
      );
      assert.equal(waitUpload(link.operationId, "error").code, "unsafe_target");
      return {};
    }
    case "askOverwrite":
      runtimeId = upload(
        "waiting_for_approval",
        [42],
        "--overwrite",
        version,
      ).operationId;
      return {};
    case "deniedOverwrite":
      waitUpload(runtimeId, "denied");
      assert.deepEqual(
        fs.readFileSync(path.join(readRoot, "written.bin")),
        Buffer.from([0, 255, 1, 254]),
      );
      return {};
    case "changeVersion":
      fs.writeFileSync(path.join(readRoot, "written.bin"), "fixture changed");
      return {};
    case "staleOverwrite":
      assert.equal(waitUpload(runtimeId, "error").code, "version_conflict");
      assert.equal(
        fs.readFileSync(path.join(readRoot, "written.bin"), "utf8"),
        "fixture changed",
      );
      return {};
    case "refreshOverwriteVersion":
      version = waitUpload(upload("starting", []).operationId, "error").version;
      assert.match(version, /^[a-f0-9]{64}$/);
      return {};
    case "overwritten":
      assert.equal(waitUpload(runtimeId, "completed").overwritten, true);
      assert.deepEqual(
        fs.readFileSync(path.join(readRoot, "written.bin")),
        Buffer.from([42]),
      );
      return {};
    case "routineOverwrite": {
      const current = waitUpload(upload("starting", []).operationId, "error");
      const saved = upload("starting", [43], "--overwrite", current.version);
      assert.equal(waitUpload(saved.operationId, "completed").overwritten, true);
      assert.deepEqual(fs.readFileSync(path.join(readRoot, "written.bin")), Buffer.from([43]));
      return {};
    }
    case "writeAuth":
      runtimeId = invoke(
        "alpha",
        [
          "file",
          "write",
          hostId,
          readRoot + "/authenticated.bin",
          "--file",
          "-",
        ],
        "starting",
        Buffer.alloc(0),
      ).operationId;
      return {};
    case "writeAuthenticated":
      assert.equal(waitUpload(runtimeId, "completed").bytesWritten, 0);
      assert.equal(
        fs.statSync(path.join(readRoot, "authenticated.bin")).size,
        0,
      );
      return {};
    case "ptyDenied":
      assert.equal(
        invoke("alpha", ["terminal", "open", hostId], "error").code,
        "denied",
      );
      return {};
    case "ptyOpen":
      ptyOpen = invoke(
        "alpha",
        ["terminal", "open", hostId],
        "waiting_for_approval",
      ).operationId;
      return { operationId: ptyOpen };
    case "ptyReady": {
      ptySession = invoke("alpha", ["operation", "status", ptyOpen], "ready")
        .result.sessionId;
      return { id: ptySession };
    }
    case "ptyReadOnly": {
      invoke("alpha", ["terminal", "read", ptySession], "ok");
      assert.equal(invoke("alpha", ["terminal", "send", ptySession, "--execute", "--stdin"], "error", Buffer.from("fixture-line")).code, "denied");
      assert.equal(invoke("alpha", ["terminal", "key", ptySession, "enter"], "error").code, "denied");
      return {};
    }
    case "ptySend": {
      const args = ["terminal", "send", ptySession, "--execute", "--stdin"];
      const line = Buffer.from("fixture-interactive-line");
      ptyInput = invoke(
        "alpha",
        args,
        "waiting_for_approval",
        line,
      ).operationId;
      assert.equal(
        invoke("alpha", args, "waiting_for_approval", line).operationId,
        ptyInput,
      );
      assert.equal(
        invoke("alpha", ["terminal", "key", ptySession, "enter"], "error").code,
        "input_pending",
      );
      return {};
    }
    case "ptyEcho": {
      invoke("alpha", ["operation", "wait", ptyInput], "completed");
      for (let retry = 0; retry < 25; retry++) {
        const page = invoke("alpha", ["terminal", "read", ptySession], "ok");
        if (Buffer.from(page.data, "base64").toString().includes("fixture-interactive-line")) return {};
        await new Promise(resolve => setTimeout(resolve, 100));
      }
      throw Error("PTY did not echo the approved line");
    }
    case "ptyAfterAdopt": {
      invoke("alpha", ["operation", "status", ptyOpen], "taken_over");
      invoke("alpha", ["operation", "status", ptyInput], "cancelled");
      const read = invoke("alpha", ["terminal", "read", ptySession], "error");
      assert.equal(read.code, "session_unavailable");
      const history = invoke("alpha", ["terminal", "history", "--session", ptySession], "error");
      assert.equal(history.panes[0].code, "session_unavailable");
      invoke("alpha", ["terminal", "status", ptySession], "error");
      invoke("alpha", ["terminal", "key", ptySession, "enter"], "error");
      invoke("alpha", ["operation", "cancel", ptyOpen], "taken_over");
      return {};
    }
    case "desktopTyped":
      for (
        let i = 0;
        i < 100 && !fs.existsSync(path.join(fixtureReports, "desktop-typed"));
        i++
      )
        await new Promise((resolve) => setTimeout(resolve, 30));
      assert.ok(fs.existsSync(path.join(fixtureReports, "desktop-typed")));
      return {};
    case "activityExec":
      runtimeId = invoke("alpha", ["exec", hostId, "--", "fixture-activity"], "waiting_for_approval").operationId;
      return {};
    case "activityOther":
      invoke("alpha", ["exec", hostId, "--", "fixture-other"], "waiting_for_approval");
      return {};
    case "activityExecDone":
      fs.writeFileSync(path.join(fixtureReports, "activity-complete"), "");
      invoke("alpha", ["operation", "wait", runtimeId], "completed");
      return {};
    case "longCommand": {
      const line = "test-argument-".repeat(12);
      invoke(
        "alpha",
        ["exec", hostId, "--", "echo", line],
        "waiting_for_approval",
      );
      return { line };
    }
    case "once":
      runtimeId = invoke(
        "alpha",
        ["exec", hostId, "--", "fixture-once", "--json", "--help"],
        "waiting_for_approval",
      ).operationId;
      return { id: runtimeId };
    case "onceDone": {
      const v = invoke(
        "alpha",
        ["operation", "wait", runtimeId],
        "error",
      ).result;
      assert.equal(v.exitCode, 7);
      assert.equal(v.stdout.data, "once-ok");
      assert.equal(v.stderr.data, "once-error");
      const saved = fs.readFileSync(
        path.join(profile, "connections.json"),
        "utf8",
      );
      assert.ok(
        !saved.includes("once-ok") &&
          !saved.includes("once-error") &&
          !saved.includes("fixture-once"),
      );
      return {};
    }
    case "authCancelled":
      return invoke("alpha", ["operation", "status", runtimeId], "cancelled");
    case "taskOpen":
      taskId = invoke(
        "alpha",
        ["task", "open", hostId, readRoot, "--minutes", "60"],
        "waiting_for_approval",
      ).operationId;
      return { id: taskId };
    case "taskEdits": {
      const ready = invoke("alpha", ["operation", "wait", taskId], "ready");
      assert.ok(ready.result.runner, "isolated runner");
      const file = readRoot + "/Makefile";
      const makefile =
        "build test:\n\t@echo project-$(ORIA_TEST_FILTER)\n\t@test ! -e '" +
        readRoot +
        "/report.bin' || ! cat '" +
        readRoot +
        '/report.bin\' >/dev/null 2>&1\n\t@echo isolated > generated\n\t@if test "$(ORIA_TEST_FILTER)" = takeover; then sleep 4; fi\n\t@if test "$(ORIA_TEST_FILTER)" = demo; then sleep 7; fi\n\t@echo done\n';
      let op = invoke(
        "alpha",
        ["task", "write", taskId, file, "--file", "-"],
        "running",
        Buffer.from(makefile),
      ).id;
      taskWait(op);
      op = invoke("alpha", ["task", "read", taskId, file], "running").id;
      const read = taskWait(op);
      assert.equal(Buffer.from(read.data, "base64").toString(), makefile);
      op = invoke(
        "alpha",
        [
          "task",
          "write",
          taskId,
          file,
          "--file",
          "-",
          "--version",
          read.version,
        ],
        "running",
        Buffer.from(makefile + "\n"),
      ).id;
      taskWait(op);
      op = invoke(
        "alpha",
        [
          "task",
          "write",
          taskId,
          file,
          "--file",
          "-",
          "--version",
          read.version,
        ],
        "running",
        Buffer.from("stale"),
      ).id;
      assert.equal(taskWait(op, "error").code, "version_conflict");
      for (const [kind, filter] of [
        ["build", "all"],
        ["test", "first"],
        ["test", "second"],
      ]) {
        op = invoke(
          "alpha",
          [
            "task",
            "run",
            taskId,
            kind,
            "--filter",
            filter,
            "--artifact",
            "generated",
          ],
          "running",
        ).id;
        const v = invoke("alpha", ["task", "wait", taskId, op], "completed");
        const status = invoke("alpha", ["task", "status", taskId], "ok").task;
        assert.equal(v.result.exitCode, 0, status.log);
        assert.equal(
          Buffer.from(v.result.artifact.data, "base64").toString(),
          "isolated\n",
        );
        assert.ok(status.log.includes("project-" + filter), status.log);
        assert.ok(!fs.existsSync(readRoot + "/generated"));
      }
      fs.mkdirSync(readRoot + "/obsolete");
      fs.writeFileSync(readRoot + "/obsolete/old.txt", "old");
      fs.writeFileSync(readRoot + "/unused.txt", "unused");
      return {};
    }
    case "demoBuild":
    case "demoTest":
      taskOp = invoke("alpha", ["task", "run", taskId, name === "demoBuild" ? "build" : "test", "--filter", "demo"], "running").id;
      return {};
    case "demoTaskDone":
      taskWait(taskOp);
      return {};
    case "taskRetryConflict": {
      const file = path.join(readRoot, "Makefile");
      const readOp = invoke("alpha", ["task", "read", taskId, file], "running").id;
      const read = taskWait(readOp);
      const data = Buffer.from(read.data, "base64");
      taskOp = invoke("alpha", ["task", "write", taskId, file, "--file", "-", "--version", read.version], "running", data).id;
      const timed = invoke("alpha", ["task", "wait", taskId, taskOp, "--timeout", "1"], "waiting_for_approval");
      assert.equal(timed.waitTimedOut, true);
      assert.equal(timed.id, taskOp);
      return { file, bytes: data.length, version: read.version };
    }
    case "taskRetryApproved":
      assert.ok(taskWait(taskOp).bytesWritten > 0);
      return {};
    case "taskDelete":
      const deletion = await startWaiting(["task","delete",taskId,readRoot + "/obsolete",readRoot + "/unused.txt"], "running");
      assert.equal(deletion.taskId, taskId);
      taskOp = deletion.id;
      return {};
    case "taskChange":
      fs.appendFileSync(
        readRoot + "/obsolete/old.txt",
        " changed during review",
      );
      return {};
    case "taskDeleted":
      assert.equal((await waitingCommand("completed", 0)).result.deleted.length, 3);
      assert.equal(taskWait(taskOp).deleted.length, 3);
      assert.ok(!fs.existsSync(readRoot + "/obsolete"));
      assert.ok(!fs.existsSync(readRoot + "/unused.txt"));
      return {};
    case "taskLongTest":
      taskOp = invoke(
        "alpha",
        ["task", "run", taskId, "test", "--filter", "takeover"],
        "running",
      ).id;
      return {};
    case "taskExtend": {
      const spec = invoke("alpha", ["task", "status", taskId], "ok").task.spec;
      spec.minutes += 10;
      return invoke(
        "alpha",
        ["task", "extend", taskId, "--file", "-"],
        "waiting_for_approval",
        spec,
      );
    }
    case "taskExtended":
      assert.equal(
        invoke("alpha", ["task", "status", taskId], "ok").task.spec.minutes,
        70,
      );
      return {};
    case "linkedPty":
      ptyOpen = invoke(
        "alpha",
        ["task", "terminal", taskId],
        "waiting_for_approval",
      ).operationId;
      return { id: "terminal:" + ptyOpen };
    case "linkedInput":
      linkedPty = invoke("alpha", ["operation", "wait", ptyOpen], "ready")
        .result.sessionId;
      return invoke(
        "alpha",
        ["terminal", "send", linkedPty, "--execute", "--stdin"],
        "waiting_for_approval",
        Buffer.from("queued-before-takeover"),
      );
    case "taskReopen": {
      const started = invoke("alpha", ["task", "open", hostId, readRoot], "starting");
      const ready = invoke("alpha", ["operation", "wait", started.operationId], "ready");
      assert.ok(ready.result.runner, "isolated runner");
      reopenedTaskId = ready.result.taskId;
      return { id: reopenedTaskId };
    }
    case "revocableTest": {
      assert.ok(reopenedTaskId && reopenedTaskId !== taskId);
      return invoke(
        "alpha",
        ["task", "run", reopenedTaskId, "test", "--filter", "takeover"],
        "running",
      );
    }
    case "taskTaken":
      assert.equal(
        invoke("alpha", ["terminal", "read", linkedPty], "error").code,
        "session_unavailable",
      );
      for (const args of [
        ["task", "read", taskId, readRoot + "/Makefile"],
        ["task", "write", taskId, readRoot + "/Makefile", "--file", "-"],
        ["task", "run", taskId, "test"],
        ["task", "end", taskId],
        ["operation", "cancel", taskId],
      ]) {
        assert.equal(
          invoke("alpha", args, "error", Buffer.from("late")).code,
          "task_closed",
        );
      }
      return {};
    case "policyRequest":
    case "policyRequestMore": {
      const verb = name === "policyRequestMore" ? "request" : "list";
      const newRequest = invoke("default", ["--agent", "Policy QA", "host", verb], "waiting_for_approval");
      assert.equal(newRequest.items, undefined);
      discovery = newRequest.operationId;
      const timed=invoke("default",["--agent","Policy QA","operation","wait",discovery,"--timeout","1"],"waiting_for_approval");
      assert.equal(timed.operationId,discovery);
      assert.equal(timed.waitTimedOut,true);
      assert.ok(invoke("default",["--agent","Policy QA","operation","list"],"ok").items.some(item=>item.operationId===discovery));
      return {};
    }
    case "policyOnce": {
      assert.equal(invoke("default", ["--agent", "Policy QA", "capabilities"], "ok").sshPreset, "highRisk");
      const receipt = invoke("default", ["--agent", "Policy QA", "operation", "wait", discovery], "completed");
      assert.deepEqual(receipt.result.items.map((h) => h.id), ["policy-a"]);
      const listed = invoke("default", ["--agent", "Policy QA", "host", "list"], "ok");
      assert.deepEqual(listed.items.map((h) => h.id), ["policy-a"]);
      return {};
    }
    case "policyAlways": {
      assert.equal(invoke("default", ["--agent", "Policy QA", "capabilities"], "ok").sshPreset, "highRisk");
      const result = invoke("default", ["--agent", "Policy QA", "host", "list"], "ok");
      assert.deepEqual(result.items.map((h) => h.id), ["policy-a"]);
      const extra = invoke("default", ["--agent", "Policy QA", "host", "request"], "waiting_for_approval");
      discovery = extra.operationId;
      return {};
    }
    case "policyDenied":
      invoke("default", ["--agent", "Policy QA", "operation", "wait", discovery], "denied");
      assert.deepEqual(invoke("default", ["--agent", "Policy QA", "host", "list"], "ok").items.map((h) => h.id), ["policy-a"]);
      return {};
    case "policyReadOnly":
      assert.equal(invoke("default", ["--agent", "Policy QA", "exec", "policy-a", "--", "true"], "error").code, "denied");
      return {};
    case "policyTightened": {
      const agent = ["--agent", "After Policy Change"];
      const request = invoke("default", [...agent, "capabilities"], "waiting_for_access");
      invoke("default", [...agent, "operation", "cancel", request.operationId], "cancelled");
      return {};
    }
    case "policyRevoked":
      assert.deepEqual(invoke("default", ["--agent", "Policy QA", "host", "list"], "ok").items, []);
      const canvas = invoke("default", ["--agent", "Policy QA", "canvas", "list"], "ok");
      assert.deepEqual(canvas.cards.map(card => card.id).sort(), ["policy-a", "policy-b"]);
      assert.ok(canvas.cards.every(card => !("address" in card) && !("user" in card)));
      assert.equal(invoke("default", ["--agent", "Policy QA", "terminal", "open", "policy-a"], "error").code, "denied");
      return {};
    case "complete":
      return {};
    case "welcomeInstalled":
      assert.equal(fs.readFileSync(path.join(profile, ".agents", "skills", "oriassh", "SKILL.md"), "utf8"),
        fs.readFileSync("src-tauri/resources/oriassh/SKILL.md", "utf8"));
      return {};
    default:
      throw Error("unexpected QA step");
  }
}
const server = http.createServer(async (req, res) => {
  if (runtime && req.url === "/fixture") {
    res.end("agent loopback verified");
    return;
  }
  if (
    req.url !== token ||
    !["tauri://localhost", "http://tauri.localhost"].includes(
      req.headers.origin,
    )
  ) {
    res.writeHead(404).end();
    return;
  }
  res.setHeader("Access-Control-Allow-Origin", req.headers.origin);
  res.setHeader("Content-Type", "application/json");
  let stageName;
  try {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const { name, error, drag } = JSON.parse(Buffer.concat(chunks));
    stageName = name;
    if (
      name === "swipe" &&
      process.platform === "darwin" &&
      drag?.length === 4 &&
      drag.every(Number.isFinite)
    ) {
      execFileSync("swift", [
        "scripts/qa/terminal-editor-click.swift",
        String(app.pid),
        ...drag.map(String),
      ]);
      console.log("swipe");
      res.end("{}");
      return;
    }
    if (error) {
      if (taskId && cli) {
        const out = spawnSync(
          cli,
          ["--profile", "alpha", "operation", "status", taskId],
          { env, encoding: "utf8" },
        ).stdout;
        console.error("Task launch receipt", out);
      }
      throw Error(error);
    }
    const result = await stage(name);
    if (name !== "serviceOpenFrame") console.log(name);
    res.end(JSON.stringify(result));
    if (name === "complete") completedStages = true;
  } catch (error) {
    res.statusCode = 400;
    res.end(JSON.stringify({ error: String(error) }));
    // A failed stage must reach the probe's finally blocks before shutdown.
    if (stageName === "failure") finish(error);
  }
});
try {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const origin = "http://127.0.0.1:" + server.address().port;
  if (transfers || (catalog && !observerOnly)) {
    const artifacts = execFileSync(
      "cargo",
      [
        "test",
        "--offline",
        "--locked",
        "--manifest-path",
        "src-tauri/Cargo.toml",
        "--lib",
        "--no-run",
        "--message-format=json",
      ],
      { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
    );
    const bin = artifacts
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line))
      .find(
        (v) => v.target?.name === "oria_ssh_lib" && v.executable,
      )?.executable;
    assert.ok(bin);
    const serverBinary = fixtureBinary(bin);
    for (let i = 0; i < 2; i++) {
      const child = spawn(
        serverBinary,
        [
          "files::tests::serve_workspace_fixture",
          "--exact",
          "--ignored",
          "--nocapture",
        ],
        { stdio: ["pipe", "pipe", "inherit"] },
      );
      sftpServers.push(child);
      const [, port] = await fixtureReady(child, /ISOLATED_SFTP_PORT=(\d+)/);
      sftpPorts.push(Number(port));
    }
    assert.equal(sftpPorts.length, 2);
  }
  if (runtime) {
    execFileSync("cargo", [
      "build",
      "--offline",
      "--locked",
      "--manifest-path",
      "src-tauri/Cargo.toml",
      "--example",
      "service_fixture",
    ], { stdio: "inherit" });
    fixture = spawn(
      fixtureBinary(path.join(debug, "examples", "service_fixture" + executable)),
      [],
      { stdio: ["pipe", "pipe", "inherit"] },
    );
    const [, sshPort, httpPort, fixtureRoot] = await fixtureReady(
      fixture, /^ISOLATED_SSH_PORT=(\d+) HEALTH_PORT=(\d+) FIXTURE_ROOT=(.+)$/,
    );
    fixtureReports = fixtureRoot;
    readRoot = posixRemote ? fixtureRoot : "/reports";
    draft.host.port = Number(sshPort);
    healthPort = Number(httpPort);
    draft.host.user = "tester";
    draft.service.port = server.address().port;
    draft.forward.targetPort = server.address().port;
    draft.forward.targetHost = "127.0.0.1";
  }
  if (serviceOpen) {
    savedDesktop = await framebuffer();
    fs.mkdirSync(profile, { recursive: true });
    fs.writeFileSync(path.join(profile, "connections.json"), JSON.stringify({
      agentAccess: { enabled: true, direct_access: true, revision: 0, agents: {} },
      hosts: [{ id: "qa-host", name: "QA desktop", address: "127.0.0.1", port: draft.host.port,
        user: "tester", identityFiles: [], source: "manual", diagnostics: [], authMethod: "password",
        tags: [], hidden: false, identitiesOnly: false, fieldSources: {}, configuredForwards: [],
        connection: { connectTimeoutSecs: 15, keepaliveIntervalSecs: 15, keepaliveMax: 3 } }],
      rules: [{ id: "qa-vnc-rule", name: "QA local viewer", hostId: "qa-host", kind: "L", bindAddress: "127.0.0.1", bindPort: 0,
        targetHost: "127.0.0.1", targetPort: savedDesktop.port, noRemoteCommand: true, remoteCommand: "", background: true,
        autoConnect: false, repeatCommandOnReconnect: false, reconnect: { enabled:false, maxAttempts:1, initialDelaySecs:1, maxDelaySecs:1 } }],
      services: [{ id: "qa-viewer", name: "QA VNC", hostIds: ["qa-host"], ruleIds:["qa-vnc-rule"],
        port: savedDesktop.port, directProtocol: "vnc", revision:"1", noLocalEnvironment:true, actions:[] }],
      trustedKeys: {}, hostSnapshots: {}, hiddenHosts: [], closeToTray: false, hostMetadata: {}, sourceFiles: [], autoSyncHosts: false,
    }));
  }
  if (catalog) {
    execFileSync("cargo",["build","--offline","--locked","--manifest-path","src-tauri/Cargo.toml","--example","terminal_fixture"]);
    const shellBinary = fixtureBinary(path.join(debug, "examples", "terminal_fixture" + executable));
    shellFixture = spawn(shellBinary, [windows ? "powershell" : "bash"], {stdio:["ignore","pipe","inherit"]});
    const [, port] = await fixtureReady(shellFixture, /ISOLATED_SSH_PORT=(\d+)/);
    shellPort = Number(port);
  }
  fs.writeFileSync(empty, catalog && !observerOnly ? `Host catalog-alias\n  HostName 127.0.0.1\n  Port ${draft.host.port}\n  User tester\n` : "");
  fs.cpSync("dist", ui, { recursive: true });
  fs.writeFileSync(
    path.join(ui, "probe.js"),
    "const canvasQA=" +
      JSON.stringify(canvas) +
      "; const transferQA=" +
      JSON.stringify(transfers) +
      "; const catalogQA=" + JSON.stringify(catalog) +
      "; const activityDemo=" + JSON.stringify(demo) +
      "; const serviceOpenQA=" + JSON.stringify(serviceOpen) +
      "; const runtimeQA=" +
      JSON.stringify(runtime) +
      "; const permissionsQA=" +
      JSON.stringify(permissions) +
      "; const welcomeQA=" + JSON.stringify(process.argv.includes("--welcome")) +
      "; const layeredPermissionsQA=" +
      JSON.stringify(layeredPermissions) +
      "; const posixRemoteQA=" +
      JSON.stringify(posixRemote) +
      "; const endpoint=" +
      JSON.stringify(origin + token) +
      ";\n" +
      (catalog ? fs.readFileSync("scripts/qa/agent-cli-catalog-probe.js", "utf8") : "") + "\n" +
      (layeredPermissions ? fs.readFileSync("scripts/qa/agent-cli-permissions-probe.js", "utf8") : "") + "\n" +
      fs.readFileSync("scripts/qa/agent-cli-probe.js", "utf8"),
  );
  fs.appendFileSync(
    path.join(ui, "index.html"),
    '<script type="module" src="/probe.js"></script>',
  );
  const conf = JSON.parse(fs.readFileSync("src-tauri/tauri.conf.json", "utf8"));
  const mac = process.platform === "darwin";
  const productName = observerOnly ? "OriaSSH Terminal QA" : "OriaSSH Agent QA";
  const overrides = {
    identifier: observerOnly ? "com.oria-ssh.qa.agent-observer" : "com.oria-ssh.qa.agent",
    productName,
    mainBinaryName: "oria-ssh",
    build: {
      frontendDist: windows ? path.relative("src-tauri", ui).replaceAll("\\", "/") : ui,
      beforeBuildCommand: "",
    },
    app: { security: { csp: conf.app.security.csp + " " + origin } },
  };
  execFileSync(
    process.execPath,
    [
      "node_modules/@tauri-apps/cli/tauri.js",
      "build",
      "--debug",
      ...(mac ? ["--bundles", "app"] : ["--no-bundle"]),
      "--config",
      JSON.stringify(overrides),
    ],
    { stdio: "inherit" },
  );
  const built = mac
    ? path.join(debug, `bundle/macos/${productName}.app/Contents/MacOS`)
    : debug;
  const bin = windows ? path.join(temp, "bin") : built;
  if (windows) {
    fs.mkdirSync(bin);
    for (const binary of ["oriassh.exe", "oria-ssh.exe"]) {
      fs.copyFileSync(path.join(built, binary), path.join(bin, binary));
    }
  }
  cli = path.join(bin, "oriassh" + executable);
  assert.ok(fs.existsSync(cli), "CLI in bundle");
  fs.mkdirSync(shellHome);
  const appEnv = catalog || layeredPermissions
    ? { ...env, ZDOTDIR: shellHome, HISTFILE: path.join(shellHome, ".history") }
    : env;
  if (catalog) appEnv.HOME = shellHome;
  if (windows && layeredPermissions) {
    // Resolve the system PowerShell before the local ConPTY starts.
    appEnv.ComSpec = path.join(process.env.SystemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
  }
  if (layeredPermissions) {
    delete appEnv.ENV;
    delete appEnv.BASH_ENV;
    if (mac) {
      appEnv.SHELL = "/bin/zsh";
      // Keep the desktop's Keychain domain reachable. Only the fixture shell changes cwd and home.
      fs.writeFileSync(path.join(shellHome, ".zshenv"), 'export HOME="$ZDOTDIR"\ncd -- "$ZDOTDIR"\n');
    }
  }
  app = spawn(path.join(bin, "oria-ssh" + executable), [], {
    env: appEnv,
    stdio: ["ignore", "ignore", "inherit"],
  });
  app.once("error", finish);
  app.once("exit", (code) => finish(completedStages && code === 0 ? null : Error("QA app exited: " + code)));
  timer = setTimeout(() => finish(Error("QA timed out")), catalog ? 600000 : demo ? 240000 : 150000);
  const error = await complete;
  if (error) throw error;
} finally {
  clearTimeout(timer);
  await Promise.all([...waitingProcesses, interrupted].map(terminate));
  await terminate(app);
  if (fixtureReports && fs.existsSync(fixtureReports)) {
    fs.writeFileSync(path.join(fixtureReports, "activity-complete"), "");
  }
  await Promise.all([...sftpServers, ...(fixture ? [fixture] : [])].map(stopFixture));
  await terminate(shellFixture);
  savedDesktop?.close();
  server.close();
  await fs.promises.rm(temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 250 });
}
