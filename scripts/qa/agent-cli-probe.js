// Injected only into the isolated native QA build.
let scenarioComplete = false;
const report = async (name, error, drag) => {
  const response = await fetch(endpoint, {
    method: "POST",
    body: JSON.stringify({ name, error, drag }),
  });
  const value = await response.json();
  if (!response.ok) throw Error(value.error);
  if (name === "complete") scenarioComplete = true;
  return value;
};
const ipc = (cmd, args = {}) => window.__TAURI_INTERNALS__.invoke(cmd, args);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let step = "initial";
async function until(read, label) {
  step = label;
  for (let i = 0; i < 180; i++) {
    const x = await read();
    if (x) return x;
    await sleep(50);
  }
  throw Error("Timeout: " + label);
}
const text = (sel, value, root = document) =>
  Array.from(root.querySelectorAll(sel)).find(
    (e) =>
      e.textContent.trim() === value && e.getBoundingClientRect().width > 0,
  );
async function clickText(sel, value, root = document) {
  (await until(() => text(sel, value, root ?? document), value)).click();
}
const snap = () => ipc("agent_snapshot");
const hasModal = () =>
  document.querySelector(
    '[data-slot="dialog-content"],[data-slot="drawer-popup"]',
  );
async function closeModal() {
  const m = hasModal();
  const close = m?.querySelector(
    '[data-slot="dialog-close"],[aria-label="Close"],[aria-label="关闭"]',
  );
  if (!close) throw Error("missing close");
  close.click();
  await until(() => !hasModal(), "closed");
}
async function settings() {
  const entry = await until(
    () =>
      document.querySelector(
        'header [data-fixed-actions="right"] button[data-agent-activity-entry]',
      ),
    "Agent activity entry",
  );
  if (entry.getAttribute("aria-expanded") !== "true") entry.click();
  const shortcut = await until(
    () =>
      document.querySelector('.agent-activity button[aria-label="Agent 访问"]'),
    "Agent settings shortcut",
  );
  shortcut.click();
  await until(
    () =>
      hasModal()
        ?.querySelector('[role="tab"][aria-selected="true"]')
        ?.textContent.includes("Agent 访问"),
    "Agent settings page",
  );
}
async function panel(hosts = false) {
  const visibleEditor = () =>
    Array.from(document.querySelectorAll("[data-agent-editor]")).find(
      (e) => e.getBoundingClientRect().width,
    );
  if (!visibleEditor()) await clickText("[data-agent-id] button", "alpha");
  const editor = await until(visibleEditor, "agent editor");
  const advanced = editor.querySelector("[data-advanced-permissions]");
  if (advanced && !advanced.open) advanced.querySelector("summary").click();
  if (hosts) {
    await clickText('[role="tab"]', "SSH 操作权限", editor);
    await clickText('[role="tab"]', "主机权限", editor);
    return until(() => {
      const control = editor.querySelector(
        '[role="combobox"][aria-label="使用 SSH 主机"]',
      );
      return (
        control?.getBoundingClientRect().width &&
        control.closest('[role="tabpanel"]')
      );
    }, "host permissions panel");
  }
  return editor;
}
async function toggle(root, label) {
  const button = await until(
    () =>
      Array.from(root.querySelectorAll('[role="switch"]')).find(
        (b) =>
          b.getAttribute("aria-label") === label &&
          !b.hasAttribute("data-disabled") &&
          b.getBoundingClientRect().width > 0,
      ),
    label,
  );
  button.click();
}
async function mode(root, label, newValue) {
  await until(
    () =>
      !document.querySelector('[aria-label="Agent 访问"][aria-busy="true"]'),
    "policy saved",
  );
  const trigger = await until(
    () =>
      root.querySelector(
        `[role="combobox"][aria-label="${label}"]:not([disabled])`,
      ),
    label,
  );
  trigger.click();
  const list = await until(
    () => document.getElementById(trigger.getAttribute("aria-controls")),
    "open " + label,
  );
  await clickText(
    '[role="option"]',
    { ask: "每次询问", deny: "禁止", allow: "允许" }[newValue],
    list,
  );
  await until(
    () => trigger.getAttribute("aria-expanded") === "false",
    "close " + label,
  );
}
async function toastAction(label) {
  await clickText(
    '[data-slot="toast"]:not([data-ending-style]) button:not(:disabled)',
    label,
  );
}
async function setPreset(name, preset) {
  const snapshot = await snap();
  const agent = snapshot.agents.find((candidate) => candidate.name === name);
  if (!agent) throw Error("Missing agent " + name);
  await ipc("agent_edit", {
    revision: snapshot.revision,
    edit: {
      op: "policyPresets",
      agent: agent.id,
      software: preset,
      ssh: preset,
      preview: agent.permissionPreview,
    },
  });
}
async function editAgent(name, op, fields) {
  const snapshot = await snap();
  const agent = snapshot.agents.find(candidate => candidate.name === name);
  if (!agent) throw Error("Missing agent " + name);
  const review = ["accountPolicy", "permission", "sshPreset"].includes(op)
    ? { preview: agent.permissionPreview }
    : {};
  await ipc("agent_edit", {
    revision: snapshot.revision,
    edit: { op, agent: agent.id, ...review, ...fields },
  });
}
function allowPrimary(name, host) {
  return editAgent(name, "accountPolicy", {
    host, login: "primary:" + host, mode: "allow", makeDefault: true,
  });
}
async function verifyWelcome() {
  const marker = "oria-tunnel.initial-preferences.v1";
  const stage = sessionStorage.getItem("welcome-stage");
  function restart(next, showWelcome) {
    sessionStorage.setItem("welcome-stage", next);
    if (showWelcome) localStorage.removeItem(marker);
    location.reload();
  }
  if (!stage) {
    localStorage.setItem("oria-tunnel-language", "zh-CN");
    return restart("defaults", true);
  }
  if (stage === "completed") {
    await until(() => document.querySelector(".app-titlebar"), "main window after welcome");
    if (document.querySelector("#welcome-cli") || (await snap()).enabled) throw Error("Welcome preferences lost on reload");
    return report("complete");
  }
  const cli = await until(() => document.querySelector("#welcome-cli"), "welcome CLI switch");
  const skill = document.querySelector("#welcome-skill");
  const changeDirectory = await until(() => text("button", "更改目录", hasModal()), "welcome directory picker");
  const path = (await ipc("agent_skill_snapshot")).defaultRoot;
  await until(() => [...hasModal().querySelectorAll("code")].some(node => node.textContent === path), "welcome destination");
  if (!cli.checked || !skill.checked) throw Error("Expected both welcome defaults on");
  if (stage === "skip-skill") await clickText("label", "添加 Skill", hasModal());
  if (stage === "skip-cli") {
    await clickText("label", "开启 CLI", hasModal());
    await until(() => skill.disabled && !skill.checked, "CLI disables Skill");
  }
  if (stage !== "defaults") await until(() => changeDirectory.disabled, "directory picker disabled after opt-out");
  await clickText("button", "开始使用", hasModal());
  await until(() => localStorage.getItem(marker) === "completed", "welcome preferences saved");
  const installed = await ipc("agent_skill_snapshot");
  if ((await snap()).enabled !== (stage !== "skip-cli")) throw Error("Unexpected CLI setting");
  if (stage === "defaults") {
    if (installed.status !== "installed") throw Error("Default welcome Skill missing");
    await report("welcomeInstalled");
    await ipc("agent_skill_remove", { expectedRoot: installed.installedRoot });
    return restart("skip-skill", true);
  }
  if (installed.status !== "missing") throw Error("Skill installed after opt-out");
  return stage === "skip-skill" ? restart("skip-cli", true) : restart("completed", false);
}
async function run() {
  if (!window.__TAURI_INTERNALS__) return;
  if (serviceOpenQA && location.hash.startsWith("#vnc")) return;
  if (welcomeQA) return verifyWelcome();
  if (
    localStorage.getItem("oria-tunnel.initial-preferences.v1") !==
      "completed" ||
    localStorage.getItem("oria-tunnel-language") !== "zh-CN"
  ) {
    localStorage.setItem("oria-tunnel-language", "zh-CN");
    localStorage.setItem("oria-tunnel.initial-preferences.v1", "completed");
    location.reload();
    return;
  }
  if (serviceOpenQA) {
    const { id } = await report("serviceOpenRequest");
    const pending = async () => (await snap()).pending.find(r => r.id === id);
    const review = await until(async () => (await pending())?.candidates, "first service approval");
    if (review.length !== 1 || review[0].id !== "qa-host") throw Error("Unexpected service approval scope");
    await toastAction("核对服务访问");
    const dialog = await until(hasModal, "saved service approval");
    for (const detail of ["QA VNC", "QA local viewer", "OriaSSH VNC", "tester"]) {
      if (!dialog.textContent.includes(detail)) throw Error("Missing service approval detail " + detail);
    }
    await clickText("button:not(:disabled)", "允许并记住此主机和账户", dialog);
    const auth = await until(async () => {
      const prompt = (await pending())?.prompt;
      return prompt?.hosts && prompt;
    }, "fixture authentication");
    const { value } = await report("fixtureInput");
    await ipc("agent_respond", { response:{ id, nonce:auth.nonce, secrets:{"qa-host":value}, remember:[], cancel:false } });
    const trust = await until(async () => {
      const prompt = (await pending())?.prompt;
      return prompt?.fingerprint && prompt;
    }, "fixture fingerprint");
    await ipc("agent_respond", { response:{ id, nonce:trust.nonce, secrets:{}, remember:[], cancel:false } });
    await report("serviceOpenResult");
    await until(async () => (await report("serviceOpenFrame")).ready, "built-in viewer completed RFB handshake");
    const remove = await until(() => document.querySelector('button[aria-label="删除 QA VNC"]:not(:disabled)'), "VNC service card delete button");
    remove.click();
    const deletion = await until(hasModal, "delete saved VNC service");
    if (!deletion.textContent.includes("QA local viewer")) throw Error("Missing running L forward in deletion preview");
    await clickText("button", "删除", deletion);
    await until(async () => {
      const after = await ipc("snapshot");
      return !after.services.some(s => s.id === "qa-viewer") && !after.rules.some(r => r.id === "qa-vnc-rule") &&
        !after.runtimes.some(r => r.ruleId === "qa-vnc-rule");
    }, "VNC service and local forward removed");
    await report("serviceOpenDeleted");
    await report("complete");
    return;
  }
  if (catalogQA) return runCatalog();
  if (layeredPermissionsQA) return runLayeredPermissions();
  if (permissionsQA) {
    for (const [id, suffix] of [["policy-a", "A"], ["policy-b", "B"]]) {
      await ipc("save_host", {host: {
        id, name: "Policy fixture " + suffix, address: "127.0.0.1",
        port: Number(new URL(endpoint).port), user: "fixture",
        identityFiles: [], source: "manual", diagnostics: [],
        connection: {connectTimeoutSecs: 15, keepaliveIntervalSecs: 15, keepaliveMax: 3},
        authMethod: "password", tags: [], hidden: false, identitiesOnly: false,
        fieldSources: {}, configuredForwards: [],
      }});
    }
    async function choose(suffix, decision) {
      await toastAction("选择主机");
      const review = await until(hasModal, "host disclosure dialog");
      if (!review.textContent.includes("启动一次本机回环转发")) {
        throw Error("missing one-time forwarding scope");
      }
      const option = await until(() => Array.from(review.querySelectorAll("label"))
        .find((label) => label.textContent.includes("Policy fixture " + suffix))
        ?.querySelector('[role="checkbox"]'), "select one host");
      option.click();
      await clickText("button:not(:disabled)", decision, review);
      await until(() => !hasModal(), "host decision saved");
    }
    await report("policyRequest");
    const notice = await until(
      () => text('[data-slot="toast"] button', "选择主机")?.closest('[data-slot="toast"]'),
      "host request toast",
    );
    const activity = document.querySelector('header [data-fixed-actions="right"] button[data-agent-activity-entry]');
    activity.click();
    const card = await until(() => document.querySelector(".agent-activity .agent-request-card"), "host request in activity");
    const headings = [notice, card].map((item) => item.querySelector(".agent-request-heading"));
    if (!headings.every(heading =>
      heading?.querySelector(".agent-action-title strong")?.textContent === "授权查看主机列表")) {
      throw Error("The host disclosure toast and activity card must share the request heading");
    }
    const originalRisk = headings[0].dataset.risk;
    for (const risk of ["normal", "attention", "danger"]) {
      headings.forEach((heading) => { heading.dataset.risk = risk; });
      const [toastStyle, cardStyle] = [notice, card].map((item) => getComputedStyle(item));
      const sides = ["borderTopWidth", "borderRightWidth", "borderBottomWidth", "borderLeftWidth"];
      if (["backgroundColor", "borderTopColor", "borderTopLeftRadius", ...sides].some((property) => toastStyle[property] !== cardStyle[property])
        || new Set(sides.map((property) => cardStyle[property])).size !== 1
        || getComputedStyle(notice.querySelector(".toast-content")).padding !== cardStyle.padding) {
        throw Error("activity card must match the toast surface for " + risk);
      }
    }
    headings.forEach((heading) => { heading.dataset.risk = originalRisk; });
    activity.click();
    await choose("A", "本次允许");
    const oncePolicy = (await snap()).agents[0];
    if (oncePolicy.visibility["policy-a"].mode !== "ask") {
      throw Error("Allow once changed the preset or the saved host permission");
    }
    await report("policyOnce");
    await report("policyRequestMore");
    await choose("A", "始终允许");
    const alwaysPolicy = (await snap()).agents[0];
    if (alwaysPolicy.visibility["policy-a"].mode !== "allow" || alwaysPolicy.visibility["policy-b"].mode !== "ask") {
      throw Error("Always allow must customize only the selected host");
    }
    await report("policyAlways");
    await choose("B", "拒绝");
    await report("policyDenied");
    await settings();
    await clickText("[data-agent-id] button", "Policy QA");
    const editor = await panel();
    await clickText('[role="tab"]', "SSH 操作权限", editor);
    const policy = async () => (await snap()).agents.find(item => item.name === "Policy QA");
    async function chooseSetting(name, value) {
      const trigger = await until(() => {
        const label = text("label", name, editor);
        return label?.closest('[data-slot="item"]')?.querySelector('[role="combobox"]:not([disabled])');
      }, name);
      trigger.click();
      const options = await until(() => document.getElementById(trigger.getAttribute("aria-controls")), name + " options");
      const option = await until(() => text('[role="option"]', value, options), value);
      if (value === "完全托管" && !option.classList.contains("text-destructive")) {
        throw Error("Full access needs danger styling");
      }
      option.click();
    }
    const review = action => until(() =>
      [...document.querySelectorAll('[role="dialog"]')].reverse()
        .find(dialog => text("button", action, dialog)), action + " confirmation");
    await chooseSetting("SSH 默认模式", "只读访问");
    await until(async () => (await policy()).sshPreset === "readOnly", "SSH read-only mode");
    if ((await policy()).softwarePreset !== "highRisk") throw Error("SSH mode changed the software preset");
    await report("policyReadOnly");
    await report("policyTightened");

    const hostPanel = await panel(true);
    const picker = await until(() => hostPanel.querySelector('[role="combobox"][aria-label="SSH 主机"]'), "host picker");
    picker.click();
    const hosts = await until(() => document.getElementById(picker.getAttribute("aria-controls")), "host picker options");
    (await until(() => [...hosts.querySelectorAll('[role="option"]')].find(item => item.textContent.includes("Policy fixture A")), "host A option")).click();
    await until(() => picker.textContent.includes("Policy fixture A"), "host A selected");
    await clickText("button[aria-expanded]", "开发与文件", hostPanel);
    await mode(hostPanel, "读取远程文件", "ask");
    await until(async () => (await policy()).hosts["policy-a"]?.fileread === "ask", "host override saved");
    await clickText('[role="tab"]', "默认权限", editor);
    await chooseSetting("设置方式", "统一设置");
    await clickText("button", "取消", await review("切换为统一设置"));
    if ((await policy()).unifiedSsh) throw Error("Cancel changed the SSH permission scope");
    await chooseSetting("设置方式", "统一设置");
    await clickText("button", "切换为统一设置", await review("切换为统一设置"));
    await until(async () => (await policy()).unifiedSsh, "uniform mode committed");
    if ((await policy()).effectiveSsh["policy-a"].fileread !== "allow") throw Error("Uniform mode did not use the default file rule");
    await chooseSetting("设置方式", "按主机设置");
    await until(async () => !(await policy()).unifiedSsh, "host modes restored");
    if ((await policy()).effectiveSsh["policy-a"].fileread !== "ask") throw Error("Host override was lost");

    await chooseSetting("SSH 默认模式", "完全托管");
    await clickText("button", "取消", await review("完全托管"));
    if ((await policy()).sshPreset !== "readOnly") throw Error("Cancel applied Full access");
    await chooseSetting("SSH 默认模式", "完全托管");
    const fullDialog = await review("完全托管");
    if (!fullDialog.textContent.includes("Policy fixture A")) throw Error("Full access review omits the enabled host");
    await clickText("button", "完全托管", fullDialog);
    await until(async () => (await policy()).sshPreset === "full", "Full access confirmed");
    await chooseSetting("SSH 默认模式", "仅高风险询问");
    await until(async () => (await policy()).sshPreset === "highRisk", "leave Full access");

    await mode(await panel(true), "使用 SSH 主机", "deny");
    await until(async () => (await policy()).visibility["policy-a"]?.mode === "deny", "host denial saved");
    await editAgent("Policy QA", "hostVisibility", { ids: ["policy-b"], mode: "deny" });
    await report("policyRevoked");
    await clickText('[role="tab"]', "软件配置权限", editor);
    await clickText("button[aria-expanded]", "配置管理", editor);
    const riskDialog = () => review("允许");
    await mode(editor, "删除配置", "allow");
    await clickText("button", "取消", await riskDialog());
    if ((await policy()).effectiveGeneral.delete !== "ask") throw Error("Cancel widened delete access");
    await mode(editor, "删除配置", "allow");
    await clickText("button", "允许", await riskDialog());
    await until(async () => (await policy()).effectiveGeneral.delete === "allow", "confirmed deletion permission");
    await report("complete");
    return;
  }
  if (canvasQA) {
    if (sessionStorage.getItem("canvas-qa-reload") === endpoint) {
      await until(
        () => document.querySelector(".host-card [data-rule-endpoint]"),
        "restored host",
      );
      const operator = (await snap()).agents.find((a) => a.name === "operator");
      const hostId = Object.keys(operator.hosts)[0];
      await ipc("agent_edit", {
        revision: (await snap()).revision,
        edit: {
          op: "hosts",
          agent: operator.id,
          ids: [hostId],
          visible: false,
        },
      });
      await ipc("agent_edit",{revision:(await snap()).revision,
        edit:{op:"permission",agent:operator.id,cap:"host",mode:"allow"}});
      await report("canvasRead");
      await report("resetPort");
      await report("resetSaved");
      const agent = (await snap()).agents.find((a) => a.name === "operator");
      await ipc("agent_edit", {
        revision: (await snap()).revision,
        edit: {
          op: "general",
          agent: agent.id,
          cap: "canvas",
          mode: "deny",
        },
      });
      await report("canvasDenied");
      await editAgent("operator", "inventoryMode", { inventory: "canvasInventory", mode: "deny" });
      await report("canvasReadDenied");
      await editAgent("operator", "inventoryMode", { inventory: "canvasInventory", mode: null });
      await editAgent("operator", "permission", { cap: "canvas", mode: null });
      await editAgent("operator", "create", { mode: "allow" });
      await setPreset("operator", "highRisk");
      const { forwardId } = await report("dynamicLinks");
      await until(() => document.querySelector(`.host-card-rule[data-canvas-rules="${forwardId}"] .port-path .connection-port:is(.react-flow__handle-left,.react-flow__handle-right)`), "dynamic forward anchored beside the SOCKS address");
      const editor = async () => {
        (await until(() => document.querySelector(`.local-card [data-edit-port="${forwardId}"]`), "dynamic forward editor entry")).click();
        return until(() => hasModal()?.querySelector(".combobox-chips"), "dynamic service picker");
      };
      const linked = async () => (await ipc("snapshot")).services.filter(s => s.ruleIds.includes(forwardId)).map(s => s.name).sort();
      const chips = await editor();
      const remove = await until(() => [...chips.querySelectorAll(".combobox-chip")].find(e => e.textContent.includes("Metrics QA"))?.querySelector("button"), "second CLI-linked service");
      remove.click();
      await clickText("button", "保存", hasModal());
      await until(async () => (await linked()).join() === "Gitea", "saved one dynamic link");
      await until(() => !hasModal(), "first dynamic save closed");
      const picker = await editor();
      const input = picker.querySelector('input[role="combobox"]');
      input.focus();
      input.dispatchEvent(new KeyboardEvent("keydown", {key:"ArrowDown", bubbles:true}));
      const option = await until(() => text('[role="option"]', "Metrics QA"), "dynamic service option");
      option.scrollIntoView({block: "nearest"});
      await until(() => {
        const box = option.getBoundingClientRect();
        return option.contains(document.elementFromPoint(box.x + box.width/2, box.y + box.height/2));
      }, "dynamic service option reachable by pointer");
      option.click();
      await until(() => [...picker.querySelectorAll(".combobox-chip")].some(chip => chip.textContent.includes("Metrics QA")), "selected second service");
      await clickText("button", "保存", hasModal());
      try {
        await until(async () => (await linked()).join() === "Gitea,Metrics QA", "saved both dynamic links");
      } catch (e) {
        const form = hasModal()?.querySelector("form");
        throw Error(JSON.stringify({error:String(e), linked:await linked(), form:form?.id, invalid:[...(form?.querySelectorAll(":invalid") ?? [])].map(i=>[i.name,i.validationMessage]), chips:picker.textContent, toasts:[...document.querySelectorAll('[data-slot="toast"]')].map(t=>t.textContent)}));
      }
      await until(() => !hasModal(), "second dynamic save closed");
      const reopened = await editor();
      if (!reopened.textContent.includes("Gitea") || !reopened.textContent.includes("Metrics QA")) throw Error("Dynamic selection lost after reopening");
      await closeModal();
      const template = await report("templatePreview");
      await toastAction("本次允许");
      await report("templateSaved");
      const card = await until(() => document.querySelector(`[data-canvas-service="${template.serviceId}"]`), "new DSH service");
      await clickText("button", "核对并启用", card);
      await until(() => hasModal()?.textContent.includes("13081") && hasModal().textContent.includes("127.0.0.1"), "DSH command review");
      await clickText("button", "启用执行", hasModal());
      await until(async () => (await ipc("snapshot")).services.find(s => s.id === template.serviceId)?.executionEnabled, "template enabled");
      await until(() => text("button", "启动", card), "localized CLI template start button");
      const replacement = await report("templateReplace");
      const original = (await ipc("snapshot")).services.find(s => s.id === replacement.serviceId);
      const oldActions = await until(() => text("summary", "原有命令和检查"), "original service definition");
      oldActions.click();
      if (!oldActions.parentElement.textContent.includes("uname -s")) throw Error("missing original command");
      const newActions = await until(() => text("summary", "替换后的命令和检查"), "replacement definition");
      newActions.click();
      await toastAction("本次允许");
      await report("templateSaved");
      const saved = (await ipc("snapshot")).services.find(s => s.id === original.id);
      if (saved.port !== original.port || saved.executionEnabled !== original.executionEnabled ||
          JSON.stringify(saved.ruleIds) !== JSON.stringify(original.ruleIds) || saved.control.statusProbe.mode !== "vncSessions")
        throw Error("template import changed service bindings or permissions");
      await report("complete");
      return;
    }
    const activity = await until(
      () => document.querySelector('header button[aria-label="Agent 活动"]'),
      "idle activity entry",
    );
    if (activity.querySelector('[data-slot="badge"]'))
      throw Error("idle badge");
    activity.click();
    const pop = await until(
      () => document.querySelector(".agent-activity"),
      "activity popover",
    );
    await until(() => pop.querySelector('[role="switch"][aria-label="开启 CLI"]'), "idle CLI switch");
    if (!pop.querySelector('button[aria-label="Agent 访问"] .lucide-bolt'))
      throw Error("missing idle state");
    pop.querySelector('button[aria-label="Agent 访问"]').click();
    await until(
      () =>
        hasModal()
          ?.querySelector('[role="tab"][aria-selected="true"]')
          ?.textContent.includes("Agent 访问"),
      "direct agent settings",
    );
    await until(
      () =>
        hasModal()
          ?.querySelector('[role="tabpanel"]:not([hidden]) [data-slot="empty"]')
          ?.textContent.includes("还没有 Agent 接入"),
      "empty identity list",
    );
    const examples = await until(
      () => hasModal()?.querySelector(".agent-examples"),
      "capability examples",
    );
    const disclosure = examples.closest("details");
    if (!disclosure.open) disclosure.querySelector("summary").click();
    if (
      examples.querySelector("code")?.textContent !== "oriassh help" ||
      examples.querySelectorAll("ul:not([aria-hidden]) li").length !== 8
    )
      throw Error("missing short command or capability examples");
    if (matchMedia("(prefers-reduced-motion: no-preference)").matches) {
      const play = examples.querySelector(".agent-examples-playback");
      play.click();
      await until(
        () =>
          getComputedStyle(examples.querySelector(".agent-examples-track"))
            .animationPlayState === "paused",
        "pause examples",
      );
      play.click();
      await until(() => examples.dataset.paused === "false", "resume examples");
    }
    await closeModal();
    await report("canvasRegister");
    await editAgent("operator", "create", { mode: "ask" });
    await editAgent("operator", "permission", { cap: "canvas", mode: "ask" });
    await editAgent("operator", "permission", { cap: "localcanvas", mode: "ask" });
    await report("canvasSetup");
    await toastAction("本次允许");
    const local = () =>
      document.querySelector(".local-card [data-rule-endpoint]");
    const host = () =>
      document.querySelector(".host-card [data-rule-endpoint]");
    const side = (await until(host, "host endpoint")).dataset.handlepos;
    for (const [key, expected] of [
      ["ArrowDown", "bottom"],
      ["ArrowUp", "top"],
      ["ArrowRight", "right"],
      ["ArrowLeft", "left"],
    ]) {
      local().dispatchEvent(
        new KeyboardEvent("keydown", { key, shiftKey: true, bubbles: true }),
      );
      await until(
        () => local()?.dataset.handlepos === expected,
        "local edge " + expected,
      );
      if (host().dataset.handlepos !== side)
        throw Error("Host endpoint moved with the local endpoint");
    }
    const moved = await report("canvasMove");
    const activeOperator = (await snap()).agents.find((a) => a.name === "operator");
    await ipc("agent_edit",{revision:(await snap()).revision,edit:{op:"hostVisibility",agent:activeOperator.id,ids:[moved.host],mode:"allow"}});
    const card = await until(
      () =>
        Array.from(document.querySelectorAll('[data-slot="toast"]')).find(
          (e) =>
            e.textContent.includes("移动主机卡片") &&
            e.textContent.includes("-429.5"),
        ),
      "canvas approval with coordinates",
    );
    const sample = card.cloneNode(true);
    sample.style.visibility = "hidden";
    sample.style.pointerEvents = "none";
    card.parentNode.append(sample);
    const actor = sample.querySelector(".agent-request-actor");
    const label = actor.querySelector("span");
    label.textContent = "Very long agent name ".repeat(12);
    const actorRect = actor.getBoundingClientRect();
    const actionRect = sample
      .querySelector(".agent-action-title")
      .getBoundingClientRect();
    if (
      label.scrollWidth <= label.clientWidth ||
      actionRect.right > actorRect.left ||
      Math.abs(
        actorRect.top +
          actorRect.height / 2 -
          actionRect.top -
          actionRect.height / 2,
      ) > 1
    )
      throw Error("long agent names must leave the action on the same row");
    const colors = ["normal", "attention", "danger"].map((risk) => {
      sample.querySelector(".agent-request-heading").dataset.risk = risk;
      return getComputedStyle(sample).backgroundColor;
    });
    sample.remove();
    if (new Set(colors).size !== 3)
      throw Error("toast background must reflect each risk level");
    const borders = getComputedStyle(card);
    if (borders.borderInlineStartWidth !== borders.borderInlineEndWidth)
      throw Error("asymmetric toast border");
    const actionRow = card.querySelector(".agent-request-actions");
    const last = actionRow.querySelector("button:last-child");
    if (
      Math.abs(
        last.getBoundingClientRect().right -
          (card.getBoundingClientRect().right -
            parseFloat(borders.borderRightWidth) -
            parseFloat(
              getComputedStyle(card.querySelector(".toast-content"))
                .paddingRight,
            )),
      ) > 2
    )
      throw Error("approval actions must align right");
    const title = card.querySelector(".agent-action-title");
    if (
      title.querySelector("svg").getBoundingClientRect().right >
      title.querySelector("strong").getBoundingClientRect().left + 1
    )
      throw Error("risk icon must precede the action title");
    await clickText("button", "始终允许整理画布", card);
    await report("canvasSaved");
    await until(
      () =>
        document
          .querySelector(`[data-id="host:${moved.host}"]`)
          ?.style.transform.includes("-429.5px"),
      "visible moved card",
    );
    for (const phase of ["localCard", "localPort", "hostPort"]) {
      await report(phase);
      if (
        (await snap()).pending.some((r) =>
          ["canvas", "localcanvas"].includes(r.summary?.runtime?.cap),
        )
      )
        throw Error("layout unexpectedly required another approval");
    }
    await report("commandEdit");
    const commandToast = await until(
      () =>
        [...document.querySelectorAll('[data-slot="toast"]')].find((el) =>
          el.textContent.includes("uname -s"),
        ),
      "command edit approval",
    );
    await clickText("button", "本次允许", commandToast);
    const { service } = await report("commandSaved");
    await until(() => {
      const cardIcon = document.querySelector(".host-card .card-icon");
      return (
        cardIcon?.querySelector(".lucide-database") &&
        getComputedStyle(cardIcon).color === "rgb(101, 67, 33)"
      );
    }, "visible host icon and accent");
    const saved = (await ipc("snapshot")).services.find(
      (item) => item.id === service,
    );
    if (saved.executionEnabled || saved.actions[0]?.command !== "uname -s")
      throw Error("command configuration");
    await until(
      () =>
        document.querySelector(
          '.local-card [data-rule-endpoint][data-handlepos="bottom"]',
        ) &&
        document.querySelector(
          '.host-card [data-rule-endpoint][data-handlepos="left"]',
        )?.style.top === "65%",
      "visible endpoint placement",
    );
    if (
      document.querySelectorAll(
        ".host-card .react-flow__handle[data-rule-endpoint]",
      ).length !== 1
    )
      throw Error("duplicate host handles");
    sessionStorage.setItem("canvas-qa-reload", endpoint);
    location.reload();
    return;
  }
  if (transferQA) {
    const { ports } = await report("transferFixtures");
    for (const [i, id] of ["qa-source", "qa-target"].entries()) {
      await ipc("save_host", {
        host: {
          id,
          name: id,
          address: "127.0.0.1",
          port: ports[i],
          user: "tester",
          identityFiles: [],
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
    await report("transferRegister");
    await editAgent("operator", "sshPreset", { preset: "prompt" });
    for (const cap of ["themecreate", "themeswitch"]) {
      await editAgent("operator", "permission", { cap, mode: "ask" });
    }
    const operator = (await snap()).agents.find((a) => a.name === "operator");
    await ipc("agent_edit",{revision:(await snap()).revision,edit:{op:"hostVisibility",agent:operator.id,ids:["qa-source","qa-target"],mode:"allow"}});
    for (const host of ["qa-source", "qa-target"]) await allowPrimary("operator", host);
    await report("transferSetup");
    await ipc("agent_edit", {
      revision: (await snap()).revision,
      edit: {
        op: "permission",
        agent: operator.id,
        host: "qa-source",
        cap: "fileread",
        mode: "allow",
      },
    });
    await settings();
    await clickText("[data-agent-id] button", "operator");
    const general = await panel();
    await clickText('[role="tab"]',"软件配置权限",general);
    if (
      !text("button[aria-expanded]", "画布布局", general) ||
      text("button[aria-expanded]", "文件传输", general)
    )
      throw Error("mixed general permissions");
    const hostPanel = await panel(true);
    if (
      text("button[aria-expanded]", "画布布局", hostPanel) ||
      !text("button[aria-expanded]", "文件传输", hostPanel)
    )
      throw Error("mixed SSH permissions");
    const picker = hostPanel.querySelector(
      '[role="combobox"][aria-label="SSH 主机"]',
    );
    picker.click();
    const sourceOption = await until(
      () =>
        Array.from(document.querySelectorAll('[role="option"]')).find((o) =>
          o.textContent.includes("qa-source"),
        ),
      "source option",
    );
    if (!sourceOption.querySelector(".agent-host-icon svg"))
      throw Error("missing host icon");
    sourceOption.click();
    await until(
      () => picker.textContent.includes("qa-source"),
      "source selected",
    );
    await clickText("button[aria-expanded]","开发与文件",hostPanel);
    await until(() => hostPanel.querySelector('[role="combobox"][aria-label="读取远程文件"]')?.textContent.includes("允许"), "source override");
    await closeModal();
    for (const [stage, label] of [
      ["themeList", "创建主题"],
      ["themeSwitch", "切换主题"],
    ]) {
      await report(stage);
      const card = await until(
        () =>
          Array.from(
            document.querySelectorAll(
              '[data-slot="toast"]:not([data-ending-style])',
            ),
          ).find(
            (n) =>
              n.querySelector(".agent-action-title strong")?.textContent ===
              label,
          ),
        label,
      );
      await clickText("button:not(:disabled)", "本次允许", card);
      await until(
        async () =>
          !(await snap()).pending.some(
            (p) =>
              p.summary?.runtime?.cap ===
              (stage === "themeList" ? "themecreate" : "themeswitch"),
          ),
        "theme approval consumed",
      );
    }
    const answeredTransferPrompts = new Set();
    try {
      for (const [stage, direction] of [
        ["uploadDirectory", "upload"],
        ["relayDirectory", "relay"],
        ["downloadDirectory", "download"],
      ]) {
        const { id } = await report(stage);
        const card = await until(
          () =>
            Array.from(document.querySelectorAll('[data-slot="toast"]')).find(
              (e) =>
                e.textContent.includes("目标目录") &&
                e.textContent.includes("Artifacts"),
            ),
          "both transfer paths",
        );
        await clickText("button", "本次允许", card);
        await until(async () => {
          const pending = (await snap()).pending.find((p) => p.id === id);
          if (pending?.prompt && !answeredTransferPrompts.has(pending.prompt.nonce)) {
            if (hasModal()) throw Error("Authentication interrupted the desktop");
            const secrets = Object.fromEntries(
              (pending.prompt.hosts ?? []).map((h) => [h.id, "fixture-only"]),
            );
            await ipc("agent_respond", {
              response: {
                id,
                nonce: pending.prompt.nonce,
                secrets,
                remember: Object.keys(secrets),
                cancel: false,
              },
            });
            answeredTransferPrompts.add(pending.prompt.nonce);
          }
          const task = (await ipc("file_snapshot")).tasks.find(
            (t) => t.id === id,
          );
          if (task && task.direction !== direction)
            throw Error("wrong queue direction");
          if (task?.phase === "failed") throw Error(JSON.stringify(task));
          return task?.phase === "completed";
        }, stage);
      }
      await report("roundtrip");
      const protectedDownload = await report("protectedDownload");
      await toastAction("本次允许");
      await report("protectedDownloadResult");
      if ((await ipc("file_snapshot")).tasks.some(t => t.id === protectedDownload.id))
        throw Error("protected download entered the transfer queue");
      await settings();
      await clickText("[data-agent-id] button", "operator");
      const directorySettings = await panel();
      await clickText('[role="tab"]', "项目授权目录", directorySettings);
      const targetCard = await until(
        () => Array.from(directorySettings.querySelectorAll('[data-slot="item-group"]'))
          .find((group) => group.textContent.includes("qa-target")),
        "directory host card",
      );
      if (text("button", "新建开发任务", targetCard)) throw Error("duplicate directory action");
      const add = () => clickText("button", "添加目录", targetCard);
      const chooser = () => Array.from(document.querySelectorAll('[role="dialog"]'))
        .find((dialog) => dialog.querySelector('h2')?.textContent === "添加目录");
      await add();
      await until(chooser, "remote directory picker");
      await until(() => text("button", "Artifacts", chooser()), "remote folder listed");
      await clickText("button", "取消", chooser());
      await until(async () => !(await ipc("file_snapshot")).sessions.some((s) => s.id.startsWith("folder-picker:")), "picker disconnected after cancel");
      if ((await snap()).agents.find((a) => a.id === operator.id).directories["qa-target"])
        throw Error("cancel granted a directory");
      await add();
      await until(() => chooser() && text("button", "Artifacts", chooser()), "remote folder listed again");
      await clickText("button", "Artifacts", chooser());
      await until(() => text("button", "Nested", chooser()), "nested folder");
      await clickText("button", "Nested", chooser());
      await until(() => chooser()?.textContent.includes("没有子目录"), "only subfolders are displayed");
      if (chooser().textContent.includes("sample.bin")) throw Error("this picker must only show folders");
      await clickText("button:not(:disabled)", "添加目录", chooser());
      await until(
        async () => (await snap()).agents.find((a) => a.id === operator.id).directories["qa-target"]?.includes("/Artifacts/Nested"),
        "saved canonical remote path",
      );
      await until(async () => !(await ipc("file_snapshot")).sessions.some((s) => s.id.startsWith("folder-picker:")), "picker disconnected after saving");
      await closeModal();
      (
        await until(
          () => document.querySelector('header button[aria-label="文件传输"]'),
          "open desktop files",
        )
      ).click();
      const queue = await until(
        () => document.querySelector(".files-queue"),
        "desktop transfer queue",
      );
      if (queue.classList.contains("collapsed"))
        queue.querySelector("button").click();
      await until(
        () => document.querySelectorAll("[data-transfer-task]").length >= 3,
        "three visible desktop transfer rows",
      );
      for (const row of document.querySelectorAll("[data-transfer-task]")) {
        if (!row.textContent.includes("operator"))
          throw Error("missing Agent in queue row");
      }
      const { id: pauseId } = await report("queueTransferPause");
      await toastAction("本次允许");
      await until(async () => (await ipc("file_snapshot")).tasks.some(t =>
        t.id === pauseId && ["queued", "scanning", "transferring"].includes(t.phase)), "Agent transfer reaches the queue");
      await report("queuePauseRequested");
      await until(async () => (await ipc("file_snapshot")).tasks.some(t =>
        t.id === pauseId && t.phase === "paused"), "agent pause updates desktop queue");
      await report("queueResumed");
      const { id: cancelId } = await report("queueControl");
      await toastAction("本次允许");
      const cancelButton = await until(
        () =>
          document.querySelector(
            `[data-transfer-task="${cancelId}"] button[aria-label="取消"]`,
          ),
        "desktop cancellation control",
      );
      cancelButton.click();
      await until(
        async () =>
          (await ipc("file_snapshot")).tasks.find((t) => t.id === cancelId)
            ?.phase === "cancelled",
        "desktop cancelled the Agent transfer",
      );
      await report("queueCancelled");
    } finally {
      await Promise.all(["qa-source", "qa-target"].map(id =>
        ipc("clear_password", { id, loginId: "primary:" + id })));
    }
    await report("complete");
    return;
  }
  const badge = (n) =>
    document.querySelector(
      `header button[aria-label="Agent 活动，${n} 个 Agent，${n} 项待处理"]`,
    );
  const idleActivity = await until(
    () =>
      document.querySelector(
        'header [data-fixed-actions="right"] button[aria-label="Agent 活动"]',
      ),
    "idle activity in fixed toolbar",
  );
  if (badge(0) || badge(1) || idleActivity.querySelector('[data-slot="badge"]'))
    throw Error("empty activity capsule");
  if (
    document.querySelector(
      'header button[aria-label="全部开启"],header button[aria-label="全部停止"]',
    )
  )
    throw Error("obsolete global forwarding controls");
  await settings();
  if (!(await snap()).enabled)
    throw Error("new install must support direct CLI access");
  await toggle(hasModal(), "开启 CLI");
  await until(async () => !(await snap()).enabled, "disabled");
  await toggle(hasModal(), "开启 CLI");
  await until(async () => (await snap()).enabled, "enabled");
  await until(
    () =>
      hasModal()
        .querySelector(".agent-examples code")
        ?.textContent.endsWith(" help"),
    "first CLI command",
  );
  await closeModal();
  await report("direct");
  await setPreset("Studio", "prompt");
  await report("directCreate");
  await until(
    () =>
      Array.from(document.querySelectorAll(".agent-request-heading")).some(
        (h) =>
          h.textContent.includes("Studio") &&
          h.textContent.includes("创建主机"),
      ),
    "named approval",
  );
  await until(() => {
    const img = document.querySelector(
      '[data-slot="toast"] .agent-request-heading img',
    );
    return img?.complete && img.naturalWidth > 0;
  }, "named agent SVG in authorization toast");
  const withIcon = (await snap()).agents;
  if (
    !withIcon.find((a) => a.name === "Studio")?.icon ||
    withIcon.find((a) => a.name === "Builder")?.icon
  )
    throw Error("icon ownership");
  await toastAction("拒绝");
  const direct = await until(async () => {
    const snapshot = await snap();
    return snapshot.pending.length === 0 && snapshot;
  }, "direct refusal saved");
  if (
    direct.pending.length ||
    direct.agents
      .map((a) => a.name)
      .sort()
      .join() !== "Builder,Studio"
  )
    throw Error("direct identities");
  for (const a of direct.agents) {
    await ipc("agent_edit", {
      revision: (await snap()).revision,
      edit: { op: "revoke", agent: a.id },
    });
  }
  await report("pair");
  await until(
    () =>
      badge(1)?.querySelector('[data-slot="badge"]')?.textContent.trim() === "1" &&
      Array.from(document.querySelectorAll(".agent-request-heading")).some(
        (heading) => heading.title === "alpha · 接入本机 CLI",
      ),
    "first-use access",
  );
  if (!badge(1).closest('[data-fixed-actions="right"]'))
    throw Error("activity placement");
  if (!badge(1).querySelector("[data-slot=trace-line]"))
    throw Error("Missing bot-message-square icon");
  const explicit = await report("second");
  await until(
    () => document.body.textContent.includes(explicit.code),
    "explicit pairing code",
  );
  await until(() => badge(2)?.querySelector('[data-slot="badge"]')?.textContent.trim() === "2", "badge 2");
  badge(2).click();
  await until(
    () =>
      document.querySelectorAll('[data-slot="popover-content"] li').length ===
      2,
    "two requests",
  );
  await report("cancelSecond");
  await until(
    () =>
      badge(1)?.querySelector('[data-slot="badge"]')?.textContent.trim() === "1" &&
      document.querySelectorAll('[data-slot="popover-content"] li').length ===
        1,
    "one request",
  );
  await clickText(
    "button",
    "允许接入",
    document.querySelector('[data-slot="popover-content"] li'),
  );
  await until(async () => (await snap()).agents.length === 1, "paired");
  await report("paired");
  await setPreset("alpha", "prompt");
  await settings();
  let group = await panel();
  await clickText('[role="tab"]', "软件配置权限", group);
  await clickText("button[aria-expanded]", "配置管理", group);
  await mode(group,"创建主机","ask");
  await until(async () => (await snap()).agents[0].createOverride === "ask","explicit create policy");
  await closeModal();
  await report("request");
  await toastAction("本次允许");
  await until(async () => (await ipc("snapshot")).rules.length === 1, "commit");
  const done = await report("completed");
  const host = done.result.hostId;
  const workspace = await ipc("snapshot");
  if (
    workspace.services.length !== 1 ||
    workspace.hosts.length !== 1 ||
    workspace.runtimes.length
  )
    throw Error("unexpected workspace");
  if (runtimeQA) {
    const fixtureHost = workspace.hosts.find(item => item.id === host);
    await ipc("save_host", { host: { ...fixtureHost, authMethod: "password" } });
  }
  await until(() => text(".host-card h2", "C007 fixture"), "canvas");
  await settings();
  group = await panel(true);
  await mode(group, "使用 SSH 主机", "allow");
  await until(async () => (await snap()).agents[0].visibility[host]?.mode === "allow", "visible");
  await allowPrimary("alpha", host);
  await report("visible");
  await closeModal();
  await report("protocolDraft");
  await until(() => {
    const approval = Array.from(document.querySelectorAll('[data-slot="toast"]'))
      .find(toast => toast.textContent.includes("自动 → HTTPS") &&
        toast.textContent.includes("未设置 → HTTP"));
    return approval?.querySelector("dl dt")?.textContent === "服务协议";
  }, "approval shows both protocol changes");
  await toastAction("本次允许");
  await report("protocolApplied");
  const menu = await until(
    () => document.querySelector('button[aria-label$=" · C007 fixture"]'),
    "host menu",
  );
  menu.click();
  await clickText('[role="menuitem"]', "编辑");
  group = await panel();
  await clickText("button[aria-expanded]", "命令", group);
  await mode(group, "执行任意命令", "ask");
  await until(
    async () => (await snap()).agents[0].hosts[host].execrisk === "ask",
    "host grant",
  );
  await closeModal();
  await settings();
  group = await panel(true);
  await clickText("button[aria-expanded]", "命令", group);
  await until(
    () =>
      group
        .querySelector(
          '[role="combobox"][aria-label="执行任意命令"] [data-slot="select-value"]',
        )
        ?.textContent.trim() === "每次询问",
    "settings reflects the policy saved from the host editor",
  ).catch((e) => {
    throw Error(
      String(e) +
        " / " +
        group.textContent +
        " / " +
        JSON.stringify(
          Array.from(group.querySelectorAll('[role="combobox"]')).map((el) => [
            el.getAttribute("aria-label"),
            el.textContent,
          ]),
        ),
    );
  });
  await mode(group, "执行任意命令", "deny");
  await until(
    async () => (await snap()).agents[0].hosts[host].execrisk === "deny",
    "host permission disabled",
  );
  await closeModal();
  await report("rename");
  const card = await until(
    () =>
      text('[data-slot="toast"] button', "拒绝")?.closest(
        '[data-slot="toast"]',
      ),
    "persistent approval",
  );
  await until(() => text(".agent-action-title strong", "修改主机配置", card), "host configuration approval heading");
  await sleep(7500);
  if (!card.isConnected || card.getBoundingClientRect().width === 0)
    throw Error("approval disappeared");
  if (navigator.userAgent.includes("Mac") && !runtimeQA) {
    const r = card
        .querySelector('[data-slot="toast-title"]')
        .getBoundingClientRect(),
      x = r.left + 5,
      y = r.top + r.height / 2;
    await report("swipe", null, [x, y, Math.min(innerWidth - 4, x + 185), y]);
  } else {
    card.querySelector('[data-slot="toast-close"]').click();
  }
  await until(() => !card.isConnected, "dismiss toast");
  if ((await snap()).pending.length !== 1)
    throw Error("dismiss consumed request");
  (await until(() => badge(1), "still pending")).click();
  const list = await until(
    () => document.querySelector('[data-slot="popover-content"] li'),
    "pending list",
  );
  await clickText("button", "拒绝", list);
  await until(
    () =>
      !badge(1) && !document.querySelector('[data-slot="popover-content"] li'),
    "empty trigger hidden",
  );
  await until(async () => (await snap()).pending.length === 0, "denied");
  await report("denied");
  const denied = (await snap()).agents[0];
  if ("blocked" in denied || "remembered" in denied) throw Error("Unexpected per-operation permission history");
  await report("rename");
  await toastAction("始终允许");
  await until(() => text(".host-card h2", "Renamed fixture"), "rename");
  await report("renamed");
  const renamedPolicy = (await snap()).agents[0];
  if (renamedPolicy.generalModes.host !== "allow" || "remembered" in renamedPolicy || "blocked" in renamedPolicy)
    throw Error("Always must update the permission setting without storing a decision");
  if (runtimeQA) {
    await remoteRun(host);
    if ((await ipc("file_snapshot")).tasks.length)
      throw Error("Ordinary Agent files appeared in the transfer queue");
  }
  await report("complete");
}
async function remoteRun(hostId) {
  const holdForViewer = async (ms = 4000) => {
    if (activityDemo) await new Promise(resolve => setTimeout(resolve, ms));
  };
  const data = await ipc("snapshot");
  const service = data.services[0];
  await ipc("save_service_profile", {
    service: {
      ...service,
      actions: [
        {
          id: "qa-status",
          kind: "status",
          label: "QA status",
          command: "fixture-json",
          mode: "command",
          timeoutSecs: 10,
          successCodes: [0],
          confirm: false,
        },
        {
          id: "qa-start", kind: "start", label: "QA start", command: "fixture-start",
          mode: "command", timeoutSecs: 10, successCodes: [0], confirm: true,
        },
        {
          id: "qa-terminal", kind: "custom", label: "QA terminal", command: "fixture-hang",
          mode: "terminal", timeoutSecs: 0, successCodes: [0], confirm: true,
        },
      ],
      control: {...service.control, startActionId: "qa-start"},
    },
  });
  const reviewed = (await ipc("snapshot")).services.find(
    (s) => s.id === service.id,
  );
  await ipc("set_service_execution", {
    id: reviewed.id,
    revision: reviewed.revision,
    enabled: true,
    reviewed: true,
  });
  const agent = (await snap()).agents[0].id;
  const edit = ({ op, ...fields }) => editAgent("alpha", op, fields);
  await edit({ op: "hostVisibility", ids: [hostId], mode: "allow" });
  await edit({ op: "permission", host: hostId, cap: "execrisk", mode: "deny" });
  for (const cap of ["runlocal", "runservice"]) {
    await edit({ op: "permission", cap, host: hostId, mode: "ask" });
  }
  try {
    await report("runForward");
    await toastAction("始终允许");
    const opener = await until(
      () => {
        const notice = [...document.querySelectorAll('[data-slot="toast"]:not([data-ending-style])')]
          .find(toast => text(".agent-action-title strong", "需认证", toast));
        return notice && text("button", "去认证", notice);
      },
      "credential toast",
    );
    await report("credentialPrompt");
    if (hasModal()) throw Error("credential dialog opened automatically");
    opener.click();
    const field = await until(
      () => hasModal()?.querySelector('input[type="password"]'),
      "credential field",
    );
    const { value } = await report("fixtureInput");
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    ).set.call(field, value);
    field.dispatchEvent(new Event("input", { bubbles: true }));
    (
      await until(
        () => hasModal()?.querySelector('input[type="checkbox"]'),
        "remember",
      )
    ).click();
    await clickText("button", "连接", hasModal());
    await until(
      async () => (await snap()).pending.find((r) => r.prompt?.fingerprint),
      "trust notification",
    );
    await report("trustPrompt");
    if (hasModal()) throw Error("trust dialog opened automatically");

    (
      await until(
        () =>
          Array.from(
            document.querySelectorAll('[data-slot="toast"] button'),
          ).find((b) => b.textContent.includes("核对 SSH 主机")),
        "trust opener",
      )
    ).click();
    await until(
      () => hasModal()?.querySelector("code.fingerprint"),
      "fingerprint dialog",
    );
    const confirm = Array.from(hasModal().querySelectorAll("button")).find(
      (b) => b.textContent.includes("信任"),
    );
    confirm.click();
    await until(
      async () =>
        (await ipc("snapshot")).runtimes.some((r) => r.status === "listening"),
      "listening",
    );
    const localHandle = () =>
      document.querySelector(".local-card .connection-port[data-listening]");
    await until(localHandle, "lit local endpoint");
    for (const [side, key] of [
      ["top", "ArrowUp"],
      ["right", "ArrowRight"],
      ["bottom", "ArrowDown"],
      ["left", "ArrowLeft"],
    ]) {
      localHandle().dispatchEvent(
        new KeyboardEvent("keydown", { key, shiftKey: true, bubbles: true }),
      );
      await until(
        () => localHandle()?.dataset.handlepos === side,
        "lit endpoint on " + side,
      );
      for (let step = 0; step < 12; step++) {
        localHandle().dispatchEvent(
          new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }),
        );
        await sleep(16);
      }
      await until(() => {
        const node = localHandle();
        if (!node) return false;
        const before = parseFloat(node.style.getPropertyValue("--rim-before")),
          after = parseFloat(node.style.getPropertyValue("--rim-after"));
        return (
          Math.min(before, after) < 39 &&
          Math.max(before, after) > 40 &&
          getComputedStyle(node, "::before").maskImage.includes("gradient")
        );
      }, "corner glow fades on " + side);
    }
    localHandle().dispatchEvent(
      new KeyboardEvent("keydown", { key: "Delete", bubbles: true }),
    );
    await report("listening");
    await until(
      async () =>
        (await ipc("snapshot")).runtimes.some((r) => r.status === "stopped"),
      "stopped",
    );
    await report("savedForward");
    await until(
      async () =>
        (await ipc("snapshot")).runtimes.some((r) => r.status === "listening"),
      "saved credentials connected",
    );
    await report("listening");
    await report("firstOsQuery");
    await toastAction("允许接入");
    await toastAction("选择主机");
    const scopeDialog = await until(hasModal, "OS query host scope");
    const firstQuery = (await snap()).pending.find(p => p.operationCapability === "query");
    if (!firstQuery || firstQuery.candidates.length !== 1 || firstQuery.candidates[0].id !== hostId) throw Error("wrong OS query host");
    await clickText("button:not(:disabled)", "本次允许", scopeDialog);
    const execNotice = await until(() => Array.from(document.querySelectorAll('[data-slot="toast"]'))
      .find(el => el.textContent.includes("uname") && el.textContent.includes("-s") && text("button", "本次允许", el)), "OS query command notification");
    await clickText("button", "本次允许", execNotice);
    if ((await report("osQueryDone")).id !== firstQuery.id) throw Error("OS query operation changed");
    const probeAgent = (await snap()).agents.find(a => a.name === "os-probe");
    await editAgent("os-probe", "hostVisibility", { ids: [hostId], mode: "allow" });
    await allowPrimary("os-probe", hostId);
    await report("authorizedOsQuery");
    await report("agentHostTest");
    await ipc("agent_edit", {revision:(await snap()).revision,edit:{op:"permission",agent:probeAgent.id,host:hostId,cap:"terminalread",mode:"deny"}});
    await report("osQueryWithoutOutput");
    await ipc("agent_edit", {revision:(await snap()).revision,edit:{op:"revoke",agent:probeAgent.id}});
    await report("scopeRegister");
    await toastAction("允许接入");
    const scope = await until(async () => (await snap()).agents.find((a) => a.name === "scope"), "admitted scoped fixture");
    const scopedStart = await report("scopeStart");
    const scopeRequest = (await snap()).pending.find((p) => p.id === scopedStart.id);
    if (scopeRequest?.operationCapability !== "runlocal" ||
        scopeRequest.candidates?.length !== 1 || scopeRequest.candidates[0].id !== hostId) {
      throw Error("forward request did not ask for the target host scope");
    }
    await toastAction("选择主机");
    await clickText("button:not(:disabled)", "始终允许", await until(hasModal, "forward host scope"));
    await report("scopeListening");
    await ipc("agent_edit", {revision:(await snap()).revision, edit:{op:"revoke",agent:scope.id}});
    await report("agentServiceConnect");
    await until(() => Array.from(document.querySelectorAll('[data-slot="toast"]'))
      .some(node => node.textContent.includes("fixture-start") && node.textContent.includes("127.0.0.1")),
      "combined start command and forward endpoint review");
    await toastAction("本次允许");
    await report("agentServiceConnected");
    await report("agentPresetTerminal");
    await toastAction("本次允许");
    const { sessionId: presetSession } = await report("agentPresetReady");
    await until(async () => (await ipc("terminal_sessions")).some(s =>
      s.id === presetSession && s.phase === "running" && s.actionId === "qa-terminal"),
      "configured action opens a shared terminal");
    await report("agentCloseTerminal");
    await toastAction("本次允许");
    await report("agentClosedTerminal");
    await until(async () => (await ipc("terminal_sessions")).some(s =>
      s.id === presetSession && s.finishedAt !== null), "authorized terminal close reaches the original pane");
    await report("runService");
    await toastAction("本次允许");
    await until(
      async () =>
        (await ipc("command_runs")).some((r) => r.phase === "succeeded"),
      "service executed",
    );
    await report("serviceDone");
    const { readRoot } = await report("root");
    // The Windows fixture exercises POSIX service commands through Git sh.
    // The scoped file and project worker scenarios require a real Unix remote.
    if (posixRemoteQA) {
      for (const cap of ["fileread", "filewrite"]) {
        await edit({ op: "permission", host: hostId, cap, mode: "allow" });
      }
      await report("approveFileDirectory");
      await toastAction("添加目录");
      await report("fileDirectoryReady");
      await settings();
      const access = await panel(true);
      await clickText("button[aria-expanded]", "开发与文件", access);
      await until(
        () => access.querySelector('[role="combobox"][aria-label="读取远程文件"]')?.textContent.includes("允许"),
        "directory read enabled",
      );
      await closeModal();
      await report("phase3Files");
      await edit({op:"permission",host:hostId,cap:"filewrite",mode:"deny"});
      await report("readOnly");
      await settings();
      const writePanel = await panel(true);
      await clickText("button[aria-expanded]", "开发与文件", writePanel);
      await mode(writePanel, "写入远程文件", "allow");
      await until(
        async () => (await snap()).agents[0].hosts[hostId].filewrite === "allow",
        "write enabled",
      );
      await closeModal();
      await report("writeNew");
      await report("agentFileMkdir");
      await edit({ op: "permission", host: hostId, cap: "filewrite", mode: "ask" });
      await report("agentFileRename");
      const renameNotice = await until(() => Array.from(document.querySelectorAll('[data-slot="toast"]'))
        .find(toast => toast.textContent.includes("before.txt") &&
          toast.textContent.includes("after.txt") && text("button", "本次允许", toast)), "review the exact rename");
      await clickText("button", "本次允许", renameNotice);
      await report("agentFileRenamed");
      for (const outcome of [
        "deniedOverwrite",
        "staleOverwrite",
        "overwritten",
      ]) {
        const afterConflict = outcome === "overwritten";
        if (afterConflict) {
          await edit({ op: "permission", host: hostId, cap: "filewrite", mode: "allow" });
          await report("refreshOverwriteVersion");
        }
        await report("askOverwrite");
        const heading = afterConflict ? "版本冲突后覆盖文件" : "覆盖已有文件";
        await until(
          () =>
            Array.from(document.querySelectorAll('[data-slot="toast"]')).some(
              (node) =>
                node.textContent.includes(heading) &&
                node.textContent.includes("written.bin"),
            ),
          "overwrite details",
        );
        if (afterConflict && text('[data-slot="toast"] button', "始终允许"))
          throw Error("Version conflict review must be one-time");
        if (outcome === "staleOverwrite") await report("changeVersion");
        await toastAction(outcome === "deniedOverwrite" ? "拒绝" : "本次允许");
        await report(outcome);
        if (outcome === "deniedOverwrite") {
          const policy=(await snap()).agents[0];
          if ("blocked" in policy) throw Error("Refusal created a persistent exception");
        }
      }
      await report("routineOverwrite");
    }
    await setPreset("alpha", "prompt");
    await edit({op:"hostVisibility",ids:[hostId],mode:"allow"});
    await edit({ op: "permission", host: hostId, cap: "execrisk", mode: "ask" });
    const { line } = await report("longCommand");
    const fold = await until(
      () => document.querySelector('[data-slot="toast"] .agent-command-fold'),
      "collapsed long command",
    );
    if (fold.open) throw Error("long command started expanded");
    fold.querySelector("summary").click();
    if (
      !fold.open ||
      !fold.querySelector(".agent-command code").textContent.includes(line)
    )
      throw Error("full command missing");
    await toastAction("拒绝");
    await report("once");
    await until(
      () =>
        Array.from(document.querySelectorAll(".agent-command code")).some(
          (code) => code.textContent === "fixture-once --json --help",
        ),
      "literal command approval",
    );
    if (text('[data-slot="toast"] button', "始终允许"))
      throw Error("persistent shell approval");
    await toastAction("本次允许");
    await report("onceDone");
    await report("activityExec");
    const liveButton = await until(() => document.querySelector('header button[aria-label="Agent 活动，1 个 Agent，1 项待处理"]'), "pending command in toolbar");
    if (liveButton.getAttribute("aria-expanded") !== "true") liveButton.click();
    const commandRow = await until(() => document.querySelector(".agent-activity .agent-request-card"), "one pending command row");
    const agentRows = () => Array.from(document.querySelectorAll(".agent-activity [data-agent-row]"))
      .filter(row => row.dataset.agentRow === commandRow.dataset.agentRow);
    await holdForViewer();
    await clickText("button", "本次允许", commandRow);
    await until(() => commandRow.classList.contains("agent-activity-card") && commandRow.textContent.includes("fixture-activity") &&
      commandRow.textContent.includes("运行中"), "approval becomes running command in place");
    if (agentRows().length !== 1) throw Error("duplicate command activity");
    await holdForViewer(6500);
    await report("activityOther");
    await until(() => commandRow.classList.contains("agent-request-card") && commandRow.textContent.includes("fixture-other"), "same agent shows next approval in place");
    if (agentRows().length !== 1) throw Error("duplicate agent row");
    await holdForViewer();
    await clickText("button", "拒绝", commandRow);
    await until(() => commandRow.classList.contains("agent-activity-card") && commandRow.textContent.includes("fixture-activity"), "remaining live command restored");
    await holdForViewer();
    await report("activityExecDone");
    await until(() => !commandRow.isConnected && document.querySelector('header button[aria-label="Agent 活动"]'), "command activity cleared on completion");
    await holdForViewer();
    if (liveButton.getAttribute("aria-expanded") === "true") liveButton.click();
    await ipc("clear_password", { id: hostId });
    await report("once");
    await toastAction("本次允许");
    await until(
      () => text('[data-slot="toast"] button', "去认证"),
      "exec credential notification",
    );
    if (hasModal())
      throw Error("exec authentication dialog opened automatically");
    await toastAction("去认证");
    await until(
      () => hasModal()?.querySelector('input[type="password"]'),
      "exec authentication field",
    );
    await clickText("button", "取消连接", hasModal());
    await until(
      async () => (await snap()).pending.length === 0,
      "authentication cancelled",
    );
    await report("authCancelled");
    const fixtureValue = await report("fixtureInput");
    if (posixRemoteQA) {
      await edit({op:"permission",host:hostId,cap:"filewrite",mode:"allow"});
      await report("writeAuth");
      const writeOpener = await until(() => {
        const notification = Array.from(
          document.querySelectorAll('[data-slot="toast"]'),
        ).find((node) => node.textContent.includes("authenticated.bin"));
        return notification && text("button", "去认证", notification);
      }, "write auth toast");
      if (hasModal())
        throw Error("write authentication dialog opened automatically");
      writeOpener.click();
      const writePassword = await until(
        () => hasModal()?.querySelector('input[type="password"]'),
        "write auth field",
      );
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      ).set.call(writePassword, fixtureValue.value);
      writePassword.dispatchEvent(new Event("input", { bubbles: true }));
      await clickText("button", "连接", hasModal());
      await until(
        async () => !(await snap()).pending.some((r) => r.prompt),
        "write credentials accepted",
      );
      await report("writeAuthenticated");
    }
    await edit({op:"permission",host:hostId,cap:"terminalopen",mode:"deny"});
    await edit({op:"permission",host:hostId,cap:"terminalsend",mode:"deny"});
    await edit({op:"permission",host:hostId,cap:"terminalexecute",mode:"deny"});
    await report("ptyDenied");
    await edit({op:"permission",host:hostId,cap:"terminalopen",mode:"ask"});
    await edit({op:"permission",host:hostId,cap:"terminalexecute",mode:"ask"});
    await edit({ op: "permission", host: hostId, cap: "terminalsend", mode: "ask" });
    await edit({ op: "permission", host: hostId, cap: "terminalread", mode: "allow" });
    const openingPty = await report("ptyOpen");
    await until(
      () => text('[data-slot="toast"] button', "本次允许"),
      "approve interactive shell",
    );
    await toastAction("本次允许");
    await until(async () => (await snap()).pending.some(request =>
      request.id === openingPty.operationId && request.kind === "auth" && request.prompt),
    "PTY auth request belongs to the original operation");
    if (hasModal()) throw Error("PTY authentication opened automatically");
    await toastAction("去认证");
    const pwd = await until(
      () => hasModal()?.querySelector('input[type="password"]'),
      "PTY auth dialog",
    );
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    ).set.call(pwd, fixtureValue.value);
    pwd.dispatchEvent(new Event("input", { bubbles: true }));
    await clickText("button", "连接", hasModal());
    await until(
      async () =>
        (await ipc("terminal_sessions")).some(
          (s) => s.agentName && s.phase === "running",
        ),
      "running SSH PTY",
    );
    const pty = await report("ptyReady");
    await edit({op:"permission",host:hostId,cap:"terminalexecute",mode:"deny"});
    await report("ptyReadOnly");
    await edit({op:"permission",host:hostId,cap:"terminalexecute",mode:"ask"});
    const activeAgentPane = () => Array.from(document.querySelectorAll('.terminal-workspace [data-terminal-pane][data-active="true"]'))
      .find(pane => text(".terminal-identity button", "停止alpha使用", pane));
    await until(activeAgentPane, "agent terminal opens panel and selects observer tab");
    const collapse = await until(() => document.querySelector('.terminal-workspace button[aria-label="折叠面板"]'), "collapse agent panel");
    collapse.click();
    await until(() => !activeAgentPane(), "agent observer panel collapsed");
    await report("ptySend");
    const lineButton = await until(() => {
      const node = Array.from(
        document.querySelectorAll('[data-slot="toast"]'),
      ).find((node) => node.textContent.includes("fixture-interactive-line"));
      return node && text("button", "\u672c\u6b21\u5141\u8bb8", node);
    }, "review exact input");
    lineButton.click();
    await report("ptyEcho");
    if (hasModal()) throw Error("Approving a terminal command opened a second confirmation");
    if (activeAgentPane()) throw Error("terminal output reopened a manually collapsed panel");
    (await until(() => document.querySelector('button[aria-label="终端"]'), "manually reopen terminal panel")).click();
    await until(() => document.querySelector(".ssh-terminal-view .shell-terminal-grid .xterm"), "shared terminal renderer for agent");
    await report("ptySend");
    await until(
      async () =>
        (await snap()).pending.some((r) => r.summary?.runtime?.resource?.input),
      "pending second input",
    );
    await clickText(".terminal-identity button", "停止alpha使用");
    const adopted = await until(
      async () =>
        (await ipc("terminal_sessions")).find(
          (s) => s.id === pty.id && !s.agentName && s.phase === "running",
        ),
      "adopt original channel",
    );
    await report("ptyAfterAdopt");
    await ipc("terminal_input", {
      id: pty.id,
      clientId: adopted.clientId,
      sequence: 1,
      bytes: Array.from(new TextEncoder().encode("user-after-adopt\r")),
    });
    await report("desktopTyped");
    await ipc("close_terminal", { id: pty.id, clientId: adopted.clientId });
    if (posixRemoteQA) {
      await edit({ op: "permission", host: hostId, cap: "develop", mode: "allow" });
      await edit({ op: "permission", host: hostId, cap: "filedelete", mode: "ask" });
      await edit({ op: "workspaceDirectoryAs", host: hostId, login: "primary:" + hostId, path: readRoot });
      const task = await report("taskOpen");
      await toastAction("本次允许");
      await toastAction("去认证");
      const taskPassword = await until(
        () => hasModal()?.querySelector('input[type="password"]'),
        "task credentials",
      );
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      ).set.call(taskPassword, fixtureValue.value);
      taskPassword.dispatchEvent(new Event("input", { bubbles: true }));
      (
        await until(
          () => hasModal()?.querySelector('input[type="checkbox"]'),
          "task remember credential",
        )
      ).click();
      await clickText("button", "连接", hasModal());
      const activity = (n) =>
        document.querySelector(
          'header button[aria-label="Agent 活动，1 个 Agent，' +
            n +
            ' 项待处理"]',
        );
      await until(() => document.querySelector('header button[aria-label="Agent 活动"]'), "idle directory does not count as work");
      await report("taskEdits");
      if (activityDemo) {
        const button = await until(() => document.querySelector('header button[aria-label="Agent 活动"]'), "idle before build demo");
        if (button.getAttribute("aria-expanded") !== "true") button.click();
        for (const stage of ["demoBuild", "demoTest"]) {
          await report(stage);
          await until(() => document.querySelector(".agent-activity-card")?.textContent.includes(stage === "demoBuild" ? "构建" : "测试"), stage);
          await report("demoTaskDone");
          await until(() => !document.querySelector(".agent-activity-card"), "directory command cleared");
          await holdForViewer(2200);
        }
        if (button.getAttribute("aria-expanded") === "true") button.click();
      }
      if ((await snap()).pending.length)
        throw Error("routine project work requested approval");
      const conflict = await report("taskRetryConflict");
      const overwrite = (await snap()).pending.find((request) => request.overwrite?.path === conflict.file);
      if (!overwrite || overwrite.overwrite.version !== conflict.version || overwrite.overwrite.bytes !== conflict.bytes) {
        throw Error("missing versioned overwrite approval");
      }
      await toastAction("覆盖已有文件");
      await report("taskRetryApproved");
      await report("taskDelete");
      await until(() => activity(1), "task + pending badge");
      const dangerToast = await until(
        () =>
          text('[data-slot="toast"] button', "查看删除清单")?.closest(
            '[data-slot="toast"]',
          ),
        "danger notification",
      );
      dangerToast.querySelector('[data-slot="toast-close"]').click();
      await until(() => !dangerToast.isConnected, "dismiss danger");
      activity(1).click();
      await clickText('[data-slot="popover-content"] button', "查看删除清单");
      await until(
        () => hasModal()?.textContent.includes("obsolete/old.txt"),
        "batch manifest",
      );
      await until(
        () => document.activeElement?.textContent === "拒绝",
        "safe focus",
      );
      await report("taskChange");
      await clickText("button", "删除这 3 项", hasModal());
      await until(
        async () => (await snap()).pending.some((r) => r.changed?.length),
        "refreshed manifest",
      );
      await toastAction("查看删除清单");
      await clickText("button", "删除这 3 项", hasModal());
      await until(() => !hasModal(), "deletion resolved");
      await report("taskDeleted");
      await report("taskExtend");
      await toastAction("允许扩展范围");
      await until(
        async () =>
          (await snap()).tasks.find((t) => t.id === task.id)?.spec.minutes === 70,
        "incremental extension",
      );
      await report("taskExtended");
      const linked = await report("linkedPty");
      await toastAction("本次允许");
      await until(
        async () =>
          (await ipc("terminal_sessions")).some(
            (s) => s.id === linked.id && s.phase === "running",
          ),
        "task PTY ready",
      );
      await until(() => activeAgentPane()?.dataset.terminalPane === linked.id, "new project terminal selected automatically");
      await report("linkedInput");
      await until(() => activity(1), "pending terminal input");
      await report("taskLongTest");
      await until(
        async () =>
          (await snap()).tasks
            .find((t) => t.id === task.id)
            ?.log.includes("project-takeover"),
        "live build output",
      );
      const activityTrigger = activity(1);
      if (activityTrigger.getAttribute("aria-expanded") !== "true") activityTrigger.click();
      const taskRow = await until(() => Array.from(document.querySelectorAll(".agent-activity li")).find(
        (li) => li.textContent.includes("reports") && text("button", "接管任务", li)
      ), "task controls in activity");
      await clickText("button", "接管任务", taskRow);
      if (hasModal()) throw Error("takeover opened a task dialog");
      await until(
        async () =>
          (await snap()).tasks.find((t) => t.id === task.id)?.control ===
          "taken_over",
        "task transferred",
      );
      const linkedSession = await until(
        async () =>
          (await ipc("terminal_sessions")).find(
            (s) => s.id === linked.id && !s.agentName && s.phase === "running",
          ),
        "original task PTY handed over",
      );
      await report("taskTaken");
      if ((await snap()).pending.length)
        throw Error("stale input review after transfer");
      await ipc("close_terminal", {
        id: linked.id,
        clientId: linkedSession.clientId,
      });
      await settings();
      const directoryEditor = await panel();
      await clickText('[role="tab"]', "项目授权目录", directoryEditor);
      const localGroup = await until(() =>
        text(".agent-host-identity strong", "此电脑", directoryEditor)?.closest('[data-slot="item-group"]'), "unified local directories");
      const localPickers = [...localGroup.querySelectorAll("button")].filter(button =>
        button.textContent.trim() === "添加目录");
      if (localPickers.length !== 1) throw Error("expected one local directory picker");
      const localIcon = localGroup.querySelector(".agent-host-icon:has(svg.lucide-monitor)");
      const hostIcon = localGroup.nextElementSibling?.querySelector(".agent-host-icon");
      if (!localIcon || !hostIcon) throw Error("missing directory device icon");
      const localBox = localIcon.getBoundingClientRect(), hostBox = hostIcon.getBoundingClientRect();
      if (!localBox.width || ["x", "width", "height"].some(key => Math.abs(localBox[key] - hostBox[key]) > 1))
        throw Error("unaligned directory icons: " + JSON.stringify([localBox, hostBox]));
      await edit({op:"localDirectories", paths:[readRoot], add:true});
      const localRemove = await until(() => Array.from(localGroup.querySelectorAll("button"))
        .find(b => b.getAttribute("aria-label") === "撤销授权 · " + readRoot), "local directory added once");
      localRemove.click();
      await until(async () => !(await snap()).agents.find(a => a.id === agent).localDirectories.length, "local directory revoked");
      const record = await until(() => Array.from(directoryEditor.querySelectorAll('details > summary')).find(
        (el) => el.textContent.includes("reports") && el.textContent.includes("已接管")
      ), "task history in authorized directories");
      record.click();
      const row = record.parentElement;
      await until(() => row.querySelector("pre[tabindex]")?.textContent.includes("done"), "continued test output");
      if (!row.textContent.includes("文件版本冲突") || !row.textContent.includes("Makefile")) throw Error("missing conflict record");
      const disclosure = Array.from(row.querySelectorAll("summary")).find((el) => el.textContent.includes("文件改动"));
      disclosure.click();
      if (row.scrollWidth > row.clientWidth + 1) throw Error("task history overflows its directory panel");
      await closeModal();
      const roots = (await snap()).agents.find((a) => a.id === agent).directories[hostId];
      if (roots?.length !== 1) throw Error("saved directory missing");
      const stopped = await report("taskReopen");
      if ((await snap()).pending.length)
        throw Error("duplicate directory approval");
      await report("revocableTest");
      const stopTrigger = await until(() => activity(0), "running project in activity");
      if (stopTrigger.getAttribute("aria-expanded") !== "true") stopTrigger.click();
      await clickText(".agent-activity button", "停止任务");
      await until(
        async () => (await snap()).tasks.find((t) => t.id === stopped.id)?.control === "revoked",
        "task stopped from activity",
      );
      if (hasModal()) throw Error("stopping a task opened a dialog");
      const retained = (await snap()).agents.find((a) => a.id === agent).directories[hostId];
      if (!retained?.includes(roots[0])) throw Error("stopping the task revoked the directory");
      const next = await report("taskReopen");
      const running = await report("revocableTest");
      await until(
        async () =>
          (await snap()).tasks
            .find((t) => t.id === next.id)
            ?.log.includes("project-takeover"),
        "revocable test started",
      );
      await settings();
      const dirPanel = await panel();
      await clickText('[role="tab"]', "项目授权目录", dirPanel);
      await clickText("button", "清除已结束记录", dirPanel);
      await until(async () => !(await snap()).tasks.some(t => t.id === stopped.id), "ended records cleared");
      if (!(await snap()).tasks.some(t => t.id === next.id) || !(await snap()).agents.find(a => a.id === agent).directories[hostId].includes(roots[0]))
        throw Error("history clearing changed the live task or directory grant");
      const remove = await until(
        () =>
          [...dirPanel.querySelectorAll("button")].find(
            (b) =>
              b.getAttribute("aria-label") ===
              "撤销授权 · " + roots[0],
          ),
        "remove active project directory",
      );
      remove.click();
      await closeModal();
      await until(
        async () =>
          (await snap()).tasks.find((t) => t.id === next.id)?.control ===
          "revoked",
        "desktop revocation",
      );
      await until(
        async () =>
          (await snap()).tasks
            .find((t) => t.id === next.id)
            ?.recent.some((r) => r.id === running.id && r.status === "cancelled"),
        "supervised process stopped",
      );
    }
    const rule = data.rules[0];
    const credentials = await report("fixtureInput");
    await ipc("start_rule", {id: rule.id, secret: credentials.value});
    await until(async () => (await ipc("snapshot")).runtimes.some(r => r.ruleId === rule.id && r.status === "listening"), "live listener before service deletion");
    const current = (await ipc("snapshot")).services.find(s => s.id === service.id);
    const targets = [{id: current.id, revision: current.revision}];
    const impact = await ipc("preview_service_deletion", {services: targets});
    if (impact.forwards.length !== 1 || impact.forwards[0].id !== rule.id) throw Error("Desktop deletion preview missed the listening forward");
    const stale = await ipc("delete_service_profiles", {services: targets, expected: {...impact, forwards: []}})
      .then(() => "", error => String(error));
    if (!stale.includes("staleAction")) throw Error("Desktop accepted a changed deletion manifest");
    for (const cap of ["delete", "forward", "service"]) {
      await edit({op: "permission", cap, mode: "ask"});
    }
    await report("cascadePreview");
    await toastAction("查看删除清单");
    const review = await until(hasModal, "service deletion manifest");
    if (!review.textContent.includes(rule.name) || !review.textContent.includes(service.name)) throw Error("Missing service or forward in deletion manifest");
    await clickText("button", "删除这 2 项", review);
    await report("cascadeDone");
    const after = await ipc("snapshot");
    if (after.rules.some(r => r.id === rule.id) || after.services.some(s => s.id === service.id) || after.runtimes.some(r => r.ruleId === rule.id)) {
      throw Error("Service deletion left configuration or runtime behind");
    }
  } finally {
    await ipc("clear_password", { id: hostId });
  }
}
run().then(() => {
  if (scenarioComplete) return ipc("quit_app");
}).catch((e) =>
  report(
    "failure",
    step +
      " / " +
      String(e) +
      " / tabs " +
      Array.from(
        document.querySelectorAll('[role="tab"][aria-selected="true"]'),
      )
        .map((t) => t.textContent)
        .join(", ") +
      " / " +
      Array.from(document.querySelectorAll('[data-slot="toast-title"]'))
        .map((e) => e.textContent)
        .join(", "),
  ),
);
