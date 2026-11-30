// Loaded only by the disposable loopback catalog tour.
async function runCatalog() {
  const { ports, temp, readRoot, observerOnly } =
    await report("catalogFixtures");
  const ids = observerOnly
    ? ["qa-shell"]
    : ["demo-ssh", "qa-source", "qa-target", "qa-shell"];
  for (const [i, id] of ids.entries()) {
    await ipc("save_host", {
      host: {
        id,
        name: id,
        appearance: { icon: { kind: "emoji", value: "🐧" }, color: "#3366aa" },
        address: "127.0.0.1",
        port: ports[i],
        user: "tester",
        identityFiles: [],
        ...(id === "qa-shell" ? { logins: [{ id: "8573c03b-7283-4030-ba32-e1956fbba1d9", label: "QA root", user: "root", authMethod: "auto", identityFiles: [] }] } : {}),
        source: "manual",
        diagnostics: [],
        connection: {
          connectTimeoutSecs: 15,
          keepaliveIntervalSecs: 15,
          keepaliveMax: 3,
        },
        authMethod: "password",
        tags: [],
        hidden: false,
        identitiesOnly: false,
        fieldSources: {},
        configuredForwards: [],
      },
    });
  }
  await report("catalogRegister");
  await setPreset("tour", "full");
  const agent = (await snap()).agents.find((a) => a.name === "tour").id;
  async function edit(change) {
    await ipc("agent_edit", {
      revision: (await snap()).revision,
      edit: { ...change, agent },
    });
  }
  {
    async function approveLoginScope(progress, decision) {
      await toastAction("选择主机");
      const dialog = await until(hasModal, "login host scope");
      const request = (await snap()).pending.find(p => p.id === progress.operationId);
      if (!request?.forLogin || request.candidates.length !== 1 || request.candidates[0].id !== "qa-shell")
        throw Error("Login request must be scoped to the named host");
      await clickText("button:not(:disabled)", decision, dialog);
    }
    await edit({ op: "hostVisibility", ids: ["qa-shell"], mode: "ask" });
    await approveLoginScope(await report("catalogLoginList"), "本次允许");
    await report("catalogLoginListDone");
    await edit({ op: "hostVisibility", ids: ["qa-shell"], mode: "ask" });
    const progress = await report("catalogLoginSwitch");
    await approveLoginScope(progress, "始终允许");
    const notice = await until(() => Array.from(document.querySelectorAll('[data-slot="toast"]'))
      .find(el => el.textContent.includes("tester") && el.textContent.includes("QA root") && text("button", "本次允许", el)), "root identity switch notification");
    const pending = (await snap()).pending.find(p => p.id === progress.operationId);
    if (pending?.summary?.loginSwitch?.to.user !== "root") throw Error("Lost identity-switch operation");
    await clickText("button", "本次允许", notice);
    const receipt = await report("catalogLoginSwitchDone");
    if (receipt.operationId !== progress.operationId || receipt.result.login.user !== "root") throw Error("Wrong switch receipt");
    await report("catalogInspectRoot");
    const back = await report("catalogLoginBack");
    const backNotice = await until(() => Array.from(document.querySelectorAll('[data-slot="toast"]:not([data-ending-style])'))
      .find(el => el.textContent.includes("QA root") && el.textContent.includes("tester") && text("button", "本次允许", el)), "switch back without repeating host selection");
    if (!(await snap()).pending.some(p => p.id === back.operationId && p.summary?.loginSwitch?.to.user === "tester")) throw Error("Missing target account");
    await clickText("button", "本次允许", backNotice);
    await report("catalogLoginBackDone");
    await edit({ op: "permission", host: "qa-shell", cap: "terminalsend", mode: "ask" });
    const opening = await report("catalogLoginTerminal");
    const request = (await snap()).pending.find(p => p.id === opening.operationId);
    if (request?.summary?.target.user !== "tester" || request.summary.runtime.cap !== "terminalsend") throw Error("Missing terminal approval after switching back");
    await toastAction("拒绝");
    await report("catalogLoginTerminalDenied");
    await edit({ op: "permission", host: "qa-shell", cap: "terminalsend", mode: "allow" });
    const preview = (await snap()).agents.find(a => a.id === agent).permissionPreview;
    await edit({ op: "permission", host: "qa-shell", cap: "terminalexecute", mode: "allow", preview });
  }
  if (!observerOnly) {
    await edit({ op: "hostVisibility", ids: ids.filter(id => id !== "qa-shell"), mode: "allow" });
    await edit({ op: "localDirectories", paths: [temp], add: true });
    await edit({ op: "roots", host: ids[0], roots: [readRoot], write: true });
    await edit({ op: "roots", host: ids[0], roots: [readRoot] });
    for (const cap of ["openservice", "openproxybrowser"]) {
      await edit({ op: "permission", host: ids[0], cap, mode: "ask" });
    }
  }
  let watchingActivity = !observerOnly;
  const seen = new Set();
  const matchedIcons = new Set();
  const sizes = new Map();
  let handling = false;
  let reviewerError;
  const timer = setInterval(async () => {
    const entry = document.querySelector(
      "header button[data-agent-activity-entry]",
    );
    if (
      watchingActivity &&
      entry &&
      entry.getAttribute("aria-expanded") !== "true" &&
      !hasModal()
    )
      entry.click();
    const rows = document.querySelectorAll(
      ".agent-activity li[data-agent-row]",
    );
    if (rows.length > 1) reviewerError = "Duplicate single-agent rows";
    for (const el of document.querySelectorAll(
      ".agent-activity [data-cli-verb]",
    )) {
      if (
        entry?.querySelector("[data-slot=trace-title]")?.textContent.trim() &&
        el.getBoundingClientRect().width &&
        el.textContent.includes("oriassh ")
      )
        seen.add(el.dataset.cliVerb);
    }
    for (const [verb, icon] of [
      ["exec", "🐧"],
      ["service run", "🧰"],
      ["forward start", "🧰"],
    ]) {
      const row = document.querySelector(
        `.agent-activity li:has([data-cli-verb="${verb}"])`,
      );
      if (
        row &&
        entry?.textContent.includes(icon) &&
        row.textContent.includes(icon)
      )
        matchedIcons.add(verb);
    }
    if (
      document.querySelector(
        '.agent-activity li:has([data-cli-verb="host add"]) .lucide-server-plus',
      ) &&
      entry?.querySelector(".lucide-server-plus")
    )
      matchedIcons.add("host add");
    const iconSlot = entry?.querySelector('[data-slot="trace-icon"]');
    const emoji = iconSlot?.querySelector(".connection-icon");
    if (emoji && !emoji.querySelector("svg") && emoji.textContent === "🐧")
      sizes.set("emoji", [
        emoji.getBoundingClientRect().width,
        emoji.getBoundingClientRect().height,
        parseFloat(getComputedStyle(emoji).fontSize),
      ]);
    const glyph = iconSlot?.querySelector("svg.lucide-server-plus");
    if (glyph)
      sizes.set("svg", [
        glyph.getBoundingClientRect().width,
        glyph.getBoundingClientRect().height,
      ]);
    if (handling || reviewerError) return;
    handling = true;
    try {
      const service = (await ipc("snapshot")).services.find(
        (s) =>
          s.name === "CLI Catalog" &&
          !s.executionEnabled &&
          s.actions?.length === 1 &&
          s.actions[0].command === "uname -s",
      );
      if (service)
        await ipc("set_service_execution", {
          id: service.id,
          revision: service.revision,
          enabled: true,
          reviewed: true,
        });
      for (const p of (await snap()).pending) {
        if (p.kind === "auth") {
          const secrets = {};
          for (const host of p.prompt.hosts ?? []) {
            if (!ids.includes(host.id)) throw Error("Unknown fixture identity");
            secrets[host.id] =
              host.id === "demo-ssh" || host.id === "qa-shell"
                ? "isolated-test-only"
                : "fixture-only";
          }
          await ipc("agent_respond", {
            response: {
              id: p.id,
              nonce: p.prompt.nonce,
              secrets,
              remember: [],
              cancel: false,
            },
          });
        } else if (p.kind === "task") {
          await ipc("agent_task_control", {
            control: {
              action: "resolve",
              id: p.taskId,
              request: p.id,
              allow: true,
            },
          });
        } else {
          const cap = p.summary?.runtime?.cap;
          const selected = p.candidates
            ?.filter((h) => h.address === "127.0.0.1")
            .map((h) => h.id);
          await ipc("agent_decide", {
            id: p.id,
            decision: ["openservice", "openproxybrowser"].includes(cap)
              ? "deny"
              : "once",
            selected,
          });
        }
      }
    } catch (error) {
      reviewerError = String(error);
    } finally {
      handling = false;
    }
  }, 100);
  try {
    if (!observerOnly) {
      const { outcomes } = await report("catalogRun");
      if (reviewerError) throw Error(reviewerError);
      if (matchedIcons.size !== 4)
        throw Error(
          "Resource icon mismatch, matched: " + [...matchedIcons].join(", "),
        );
      const emoji = sizes.get("emoji"),
        svg = sizes.get("svg");
      if (
        !emoji ||
        !svg ||
        emoji.some((px, i) => Math.abs(px - svg[i % 2]) > 0.1)
      )
        throw Error(
          "Activity glyph sizes differ: " + JSON.stringify({ emoji, svg }),
        );
      const missing = Object.keys(outcomes).filter((v) => !seen.has(v));
      if (missing.length)
        throw Error("Activity panel missed " + missing.join(", "));
    }
    const caption = () => document.querySelector("header [data-agent-activity-entry] [data-slot=trace-title]");
    await report("catalogFastHelp");
    await until(() => caption()?.textContent.includes("已获取帮助信息"), "fast command readable after exit");
    await sleep(1200);
    if (!caption()?.textContent.includes("已获取帮助信息")) throw Error("Fast command flashed and disappeared");
    watchingActivity = false;
    const entry = document.querySelector("header [data-agent-activity-entry]");
    if (entry.getAttribute("aria-expanded") !== "true") entry.click();
    for (const [step, verb, expected] of [
      ["catalogActivityForwards", "forward list", "已获取转发列表"],
      ["catalogActivityLayout", "canvas local move", "已调整布局"],
      ["catalogActivityFailure", "terminal history", "操作失败"],
    ]) {
      await report(step);
      await until(() => {
        const code = document.querySelector(`[data-cli-verb="${verb}"]`);
        return code?.textContent === "oriassh " + verb &&
          code.closest("li")?.querySelector("[data-slot=trace-title]")?.textContent === expected &&
          caption()?.textContent === expected;
      }, verb + " activity caption and command");
    }
    document
      .querySelector('header [data-agent-activity-entry][aria-expanded="true"]')
      ?.click();
    const { session } = await report("catalogShellOpen");
    const stopLabel = "停止tour使用";
    const pane = () =>
      Array.from(document.querySelectorAll(".terminal-session-panel")).find(
        (el) =>
          el.getBoundingClientRect().width && text(".terminal-identity button", stopLabel, el),
      );
    const readonly = () =>
      pane()?.querySelector(
        ".shell-transcript.integrated .shell-edit textarea[readonly]",
      );
    await until(readonly, "real SSH shell shows shared readonly command row");
    if (
      !pane().querySelector(".shell-heading .shell-path") ||
      pane().querySelector(".shell-edit textarea:not([readonly])")
    )
      throw Error("Observer layout differs from smart terminal");
    const originalXterm = pane().querySelector(".xterm");
    const press = (el, key, options) => el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...options }));
    const stagedInput = (command) => until(() => {
      const field = pane()?.querySelector(".shell-sticky .shell-edit textarea[data-agent-draft]");
      return field?.value === command && !field.readOnly && field;
    }, "draft appears in the target pane's command input");
    await report("catalogStage");
    press(await stagedInput("echo qa-staged-only"), "Escape");
    await until(() => readonly() && !readonly().hasAttribute("data-agent-draft"), "discard restores the original prompt");
    await report("catalogStageForUser");
    const staged = await stagedInput("echo qa-inline-run");
    if (staged.closest(".shell-edit").querySelector("button")) throw Error("Staged input has extra action buttons");
    const setDraftValue = (field, value) => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(field, value);
      field.setSelectionRange(value.length, value.length);
      field.dispatchEvent(new Event("input", { bubbles: true }));
    };
    setDraftValue(staged, "echo qa-inline-edited");
    await stagedInput("echo qa-inline-edited");
    press(staged, "Enter", { isComposing: true });
    await sleep(100);
    if (!staged.isConnected) throw Error("IME Enter submitted the staged command");
    press(staged, "Enter");
    await until(() => Array.from(pane()?.querySelectorAll(".shell-block") ?? []).some(
      (block) => block.textContent.includes("echo qa-inline-edited") && block.querySelector(".shell-output-text")?.textContent.includes("qa-inline-edited"),
    ), "Enter runs the edited command in the same terminal");
    await report("catalogStageResult");
    await report("catalogShellLine");
    await until(
      () =>
        readonly() &&
        Array.from(pane().querySelectorAll(".shell-block")).some(
          (el) =>
            el.textContent.includes("echo observer-output") &&
            el.textContent.includes("observer-output"),
        ),
      "archived command and output in shared transcript",
    );
    const draft = () => pane()?.querySelector(".shell-edit textarea:not([readonly])");
    const setDraft = (value) => setDraftValue(draft(), value);
    press(readonly(), "ArrowUp");
    await until(() => pane().querySelector('[role="listbox"]')?.textContent.includes("echo observer-output"), "observer can browse command history");
    if (readonly().value !== "") throw Error("Viewing history changed the observed shell");
    press(readonly(), "Escape");
    if (text("button", "\u53c2\u4e0e\u8f93\u5165", pane()) || text("button", "\u4ea4\u8fd8\u8f93\u5165", pane()))
      throw Error("Unexpected manual input ownership controls");
    await report("catalogRequestInput");
    await until(draft, "Agent request enables the same smart command editor");
    setDraft("git statu");
    await until(() => pane().querySelector(".shell-ghost")?.textContent === "s", "inline git status hint");
    press(draft(), "Tab");
    await until(() => pane().querySelector('[role="listbox"]')?.textContent.includes("status"), "participant command completion list");
    press(draft(), "Escape");
    setDraft("");
    press(draft(), "ArrowUp");
    await until(() => draft()?.value === "echo observer-output", "participant recalls actual previous command");
    press(draft(), "Escape");
    setDraft("echo participant-smart-editor");
    press(draft(), "Enter");
    await report("catalogInputSubmitted");
    await until(() => readonly() && Array.from(pane().querySelectorAll(".shell-block")).some(el => el.textContent.includes("participant-smart-editor")), "submission returns the same PTY to the Agent");
    await report("catalogRequestInput");
    await until(draft, "another input request is editable in the same pane");
    setDraft("echo /dev/nul");
    await sleep(45);
    press(draft(), "Tab");
    await until(() => pane().querySelector(".xterm-rows")?.textContent.includes("/dev/null"), "same shell completes an actual filename");
    const nativeField = pane().querySelector(".xterm-helper-textarea");
    nativeField.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true }));
    await report("catalogInputSubmitted");
    await until(() => readonly() && Array.from(pane().querySelectorAll(".shell-block")).some(el => el.textContent.includes("echo /dev/null")), "submission after native completion returns input to the Agent");
    await report("catalogShellFullscreen");
    await until(
      () =>
        !readonly() &&
        pane()?.querySelector(
          ".shell-transcript[data-fullscreen] .ssh-terminal-screen:not(.shell-screen-hidden)",
        ),
      "fullscreen SSH program is visible",
    );
    const shellActive = () => caption()?.closest("[data-status=running]") && caption().textContent.includes("read -r answer");
    await until(shellActive, "toolbar shows actual PTY command after terminal send exited");
    await report("catalogShellRead");
    for (let i = 0; i < 14; i++) {
      if (!shellActive()) throw Error("Live PTY command disappeared during execution");
      await sleep(500);
    }
    const raw = () => pane()?.querySelector(".xterm-helper-textarea");
    const paste = (value) => {
      const data = new DataTransfer();
      data.setData("text/plain", value);
      raw().dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data }));
    };
    const enter = () => raw().dispatchEvent(new KeyboardEvent("keydown", {
      key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true,
    }));
    async function requestInput(step = "catalogRequestInput") {
      await report(step);
      await until(() => pane()?.textContent.includes("正在等你输入") && (document.activeElement === raw() || document.activeElement === draft()), "requested terminal accepts input automatically");
      await report("catalogHumanOwnsInput");
    }
    await requestInput();
    paste("menu-choice");
    enter();
    await report("catalogInputSubmitted");
    await until(readonly, "original smart prompt after desktop menu choice");
    await report("catalogHiddenPrompt");
    await until(() => pane()?.querySelector(".shell-sudo-prompt:not([hidden])"), "test remote hidden-input prompt");
    await until(() => pane()?.textContent.includes("正在等你输入"), "password prompt hands input to desktop");
    await until(() => document.activeElement === raw(), "password prompt focuses the same terminal");
    await report("catalogHumanOwnsInput");
    paste("fixture-private-value");
    enter();
    await report("catalogPasswordSubmitted");
    await until(readonly, "second handback restores original smart prompt");
    await report("catalogVerifySharedInput");
    await until(readonly, "readonly smart prompt restored");
    await until(() => !shellActive(), "remote prompt clears foreground command");
    await report("catalogReadChoice");
    await until(() => pane()?.querySelector(".xterm-rows")?.textContent.includes("Choose y/n:"), "single-key program waiting");
    await requestInput("catalogRequestKey");
    for (const type of ["keydown", "keypress", "keyup"]) {
      const code = type === "keypress" ? 121 : 89;
      raw().dispatchEvent(new KeyboardEvent(type, {key:"y", code:"KeyY", charCode:type === "keypress" ? 121 : 0, keyCode:code, which:code, bubbles:true, cancelable:true}));
    }
    await report("catalogInputSubmitted");
    await until(readonly, "single key returns input without Enter");
    await report("catalogCheckChoice");
    await requestInput();
    await until(draft, "explicit input request at a shell prompt uses the smart command editor");
    await clickText("button", "取消", pane());
    await report("catalogInputCancelled");
    await until(readonly, "cancelled request keeps the same PTY available");
    await clickText("button", stopLabel, pane());
    await until(
      async () =>
        (await ipc("terminal_sessions")).find(
          (s) => s.id === session && !s.agentName && s.phase === "running",
        ),
      "same observed PTY handed to desktop",
    );
    await report("catalogReattach");
    await until(() => pane()?.querySelector(".xterm") === originalXterm, "reattach retains the same xterm");
    await clickText("button", stopLabel, pane());
    const desktopOwner = (await ipc("terminal_sessions")).find(s => s.id === session).clientId;
    const remote = await ipc("open_terminal", {request:{hostId:"qa-shell",clientId:desktopOwner, requestId:crypto.randomUUID(),cols:80,rows:24,noLocalEnvironment:true,secrets:{"qa-shell":"isolated-test-only"}}});
    const tabFor = label => Array.from(document.querySelectorAll(".terminal-tab-entry [role=tab]")).findLast(e => e.querySelector(".terminal-tab-label")?.textContent === label);
    (await until(() => tabFor(remote.label),"new desktop SSH tab")).click();
    const section = s => document.querySelector('[data-terminal-session="' + s.id + '"]');
    async function submit(s, command) {
      const field = await until(() => section(s)?.querySelector(".shell-edit textarea:not([readonly])"),"desktop command editor");
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(field,command);
      field.dispatchEvent(new Event("input",{bubbles:true}));
      await sleep(40);
      press(field,"Enter");
      await until(() => Array.from(section(s).querySelectorAll(".shell-block")).some(e => e.textContent.includes(command)), "desktop command completed");
    }
    await submit(remote,"echo qa-history-one");
    await submit(remote,"echo qa-history-two");
    const local = await ipc("open_local_terminal",{clientId:desktopOwner,requestId:crypto.randomUUID(),cols:80,rows:24});
    const localTab = await until(() => Array.from(document.querySelectorAll(".terminal-tab-entry [role=tab]")).find(e=>e.textContent.includes(local.label)), "local tab");
    localTab.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowRight",altKey:true,bubbles:true,cancelable:true}));
    await until(() => section(local)?.dataset.grouped==="true" && section(remote)?.dataset.grouped==="true","mixed split tab");
    await submit(local,"echo qa-history-local");
    await report("catalogSingleHistory");
    await ipc("share_local_terminal_history",{id:local.id,clientId:desktopOwner,agent});
    await report("catalogSplitHistory");
    await ipc("share_local_terminal_history",{id:local.id,clientId:desktopOwner,agent:null});
    await report("catalogSingleHistory");
    const surface = section(remote).querySelector(".shell-surface");
    surface.dispatchEvent(new MouseEvent("contextmenu",{button:2,bubbles:true,cancelable:true,clientX:40,clientY:140}));
    await clickText('[role=menuitem]',"交给 tour");
    await until(async () => (await ipc("terminal_sessions")).find(s=>s.id===remote.id && s.agentName==="tour"),"same desktop terminal delegated");
    const delegated = await report("catalogDelegated");
    if (delegated.sessionId!==remote.id) throw Error("CLI opened a different terminal");
    await until(() => Array.from(section(remote).querySelectorAll(".shell-block")).some(e=>e.textContent.includes("delegated-original-pty")), "authorized input ran on original desktop PTY");
    watchingActivity = true;
    if (reviewerError) throw Error(reviewerError);
    await report("catalogInterrupt");
    await until(
      () => document.querySelector('.agent-activity [data-cli-verb="icon set"]'),
      "interrupted CLI shown",
    );
    await report("catalogKill");
    await until(
      () => !document.querySelector(".agent-activity li"),
      "idle after CLI terminated",
    );
    await sleep(1000);
    await report("complete");
  } finally {
    clearInterval(timer);
  }
}
