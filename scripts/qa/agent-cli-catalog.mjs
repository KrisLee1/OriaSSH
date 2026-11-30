// Native QA tour. The caller supplies only the disposable workspace and loopback fixtures.
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import assert from "node:assert/strict";

export function catalogDemo({ cli, env, temp, readRoot, healthPort }) {
  const args = ["--profile", "tour"];
  const help = JSON.parse(
    execFileSync(cli, [...args, "help", "--json"], { env }),
  );
  const verbs = new Set(
    help.commands.flatMap((g) =>
      g.usage.map((line) =>
        line
          .split(" ")
          .filter((_, i, a) =>
            a.slice(0, i + 1).every((w) => /^[a-z][a-z-]*$/.test(w)),
          )
          .join(" "),
      ),
    ),
  );
  verbs.add("version");
  const outcomes = {};
  const unexpected = [];
  const hold = Math.max(
    500,
    Math.min(5000, Number(env.ORIASSH_QA_TOUR_MS) || 2300),
  );
  function call(verb, rest = [], input, options = {}) {
    assert.ok(verbs.has(verb), verb);
    const firstVisit = !outcomes[verb];
    const v = spawnSync(
      cli,
      [
        ...args,
        ...(options.async ? ["--no-wait"] : []),
        ...(verb === "version" ? ["--version", "--json"] : verb.split(" ")),
        ...rest,
      ],
      {
        env,
        encoding: "utf8",
        timeout: 22000,
        input: typeof input === "string" ? input : JSON.stringify(input),
      },
    );
    let reply;
    try {
      reply = JSON.parse(v.stdout);
    } catch {
      reply = {};
    }
    const status =
      reply.status || (v.status === 0 ? "ok" : v.error?.code || "error");
    outcomes[verb] = status;
    const browser = [
      "service open",
      "forward open",
      "forward open-browser",
    ].includes(verb);
    if (
      browser
        ? status !== "denied" && reply.code !== "denied"
        : ![
            "ok",
            "paired",
            "previewed",
            "waiting_for_input",
            "completed",
            "ready",
            "running",
            "cancelled",
          ].includes(status)
    ) {
      unexpected.push({ verb, status, code: reply.code });
    }
    console.log("DEMO", verb, status, reply.code ?? "");
    // Give the viewer time between calls. Every CLI process runs at normal speed.
    if (firstVisit) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, hold);
    return reply;
  }
  const host = "demo-ssh",
    local = path.join(temp, "CatalogFile.txt"),
    received = path.join(temp, "Received");
  fs.mkdirSync(received, { recursive: true });
  fs.writeFileSync(local, "OriaSSH isolated catalog demo\n");
  const text = "catalog file\n";
  fs.writeFileSync(
    path.join(readRoot, "Makefile"),
    "build test:\n\t@echo catalog-ok\n",
  );
  fs.writeFileSync(path.join(readRoot, "disposable.txt"), "delete in QA\n");
  call("help", ["--json"]);
  call("version");
  call("pair", ["--name", "tour"]);
  call("capabilities");
  call(
    "icon set",
    ["--file", "-"],
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="#2a86af"/></svg>',
  );
  call("icon clear");
  call("host icons");
  call("config icons");
  call("host add", ["catalog-alias"]);
  call("host request");
  call("host list");
  const logins = call("host logins", [host]);
  call("host use-login", [host, logins.currentLoginId || "primary"]);
  call("config list");
  const definition = {
    hostId: host,
    service: {
      name: "CLI Catalog",
      appearance: { icon: { kind: "emoji", value: "🧰" }, color: "#aa6633" },
      port: healthPort,
      commands: [
        {
          id: "start",
          kind: "start",
          label: "start",
          command: "uname -s",
          timeoutSecs: 10,
          successCodes: [0],
          confirm: true,
        },
      ],
    },
    forward: {
      kind: "L",
      name: "Catalog HTTP",
      bindAddress: "127.0.0.1",
      bindPort: 0,
      targetHost: "127.0.0.1",
      targetPort: healthPort,
    },
  };
  const preview = call("config preview", ["--file", "-"], definition);
  const saved =
    call("config apply", ["--plan", preview.planId || "missing"]).result ?? {};
  const service = saved.serviceId ?? "catalog-service",
    forward = saved.forwardId ?? "catalog-forward";
  call("canvas list");
  call("canvas get", [host]);
  call("canvas move", [host, "440", "145"]);
  call("canvas local get");
  call("canvas local move", ["30", "55"]);
  call("canvas port get", [host, forward, "host"]);
  call("canvas port set", [host, forward, "host", "right", "0.65"]);
  call("canvas port reset", [host, forward, "host"]);
  call("service list");
  call("service template list");
  call("service template show", ["dsh"]);
  call("service template draft", ["dsh", "--host", host, "--service", service]);
  call("forward list");
  const started = call("forward start", [forward]);
  call("forward status", [forward]);
  call("service run", [service, "--host", host, "--action", "start"]);
  call("service open", [service, "--via", forward]);
  call("forward open", [forward]);
  const proxyPlan = call("config preview", ["--file", "-"], {
    hostId: host,
    forward: {
      kind: "D",
      name: "QA SOCKS",
      bindAddress: "127.0.0.1",
      bindPort: 0,
    },
  });
  const proxy = call("config apply", ["--plan", proxyPlan.planId || "missing"])
    .result?.forwardId;
  call("forward start", [proxy]);
  call("forward open-browser", [proxy ?? forward, "--browser", "chrome"]);
  call("forward stop", [forward]);
  const theme = call("theme template");
  call("theme tokens", ["color.primary"]);
  const themes = call("theme list").result;
  call("theme show", [themes?.active || "oria-default"]);
  const created = call(
    "theme create",
    ["--name", "Catalog Coast", "--file", "-"],
    theme,
  );
  call("theme use", [created.result?.id ?? themes?.active ?? "oria-default"]);
  call("transfer upload", ["qa-source", local, "/"]);
  call("transfer between", ["qa-source", "/CatalogFile.txt", "qa-target", "/"]);
  call("transfer download", ["qa-target", "/CatalogFile.txt", received]);
  const file = readRoot + "/catalog.txt";
  call("file list", [host, readRoot]);
  call("file write", [host, file, "--file", "-"], text);
  call("file read", [host, file]);
  call("exec", [host, "--", "uname", "-s"]);
  const terminal =
    call("terminal open", [host]).result?.sessionId ?? "catalog-terminal";
  call("terminal send", [terminal, "--stdin"], "pwd\n");
  call("terminal execute", [terminal]);
  call("terminal attach", [terminal]);
  call("terminal status", [terminal]);
  call("terminal read", [terminal]);
  call("terminal sessions");
  call("terminal last", [host]);
  call("terminal history");
  call("terminal key", [terminal, "enter"]);
  const inputTurn = call("terminal request-input", [terminal], undefined, {async:true});
  call("operation cancel", [inputTurn.operationId]);
  const task =
    call("task open", [
      host,
      readRoot,
      "--name",
      "Catalog project",
      "--minutes",
      "15",
    ]).result?.taskId ?? "catalog-project";
  call("task list");
  const state = call("task status", [task]);
  call("task extend", [task, "--file", "-"], {
    ...state.task.spec,
    minutes: 25,
  });
  call("task files", [task, readRoot]);
  call("task read", [task, file]);
  call("task write", [task, readRoot + "/build-note.txt", "--file", "-"], text);
  const test = call("task run", [task, "test"], undefined, { async: true });
  call("task wait", [task, test.id || "missing"]);
  call("task delete", [task, readRoot + "/disposable.txt"]);
  call("task terminal", [task]);
  call("task end", [task]);
  call("operation list");
  call("operation status", [
    created.operationId || started.operationId || "missing",
  ]);
  call("operation wait", [
    created.operationId || started.operationId || "missing",
    "--timeout",
    "1",
  ]);
  const live = call("terminal open", [host]);
  call("operation cancel", [live.operationId || "missing"]);
  assert.deepEqual(new Set(Object.keys(outcomes)), verbs);
  assert.deepEqual(unexpected, [], "Unexpected CLI outcomes");
  console.log("Verified", verbs.size, "distinct CLI commands");
  return { outcomes };
}
