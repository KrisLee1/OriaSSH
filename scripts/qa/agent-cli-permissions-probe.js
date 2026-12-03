// Runs in the temporary desktop bundle with the loopback SSH fixture.
async function runLayeredPermissions() {
  const { port, blockedLogin, profile, downloads, localDirectory, localDeleteTarget } = await report("layeredFixture");
  const dev = "layered-dev";
  const prod = "layered-prod";
  const setup = "layered-setup";
  const unassigned = "layered-no-account";
  const blocked = "layered-restricted";
  const login = (id) => "primary:" + id;
  const longAccountLabel = "Deployment Automation Account for Build, Review, Release and Recovery · ".repeat(3).trim();
  const saveHost = (id, logins = [], fields = {}) => ipc("save_host", {
    host: {
      id, logins, name: id, address: "127.0.0.1", port, user: "tester",
      identityFiles: [], source: "manual", diagnostics: [],
      connection: { connectTimeoutSecs: 15, keepaliveIntervalSecs: 15, keepaliveMax: 3 },
      authMethod: "password", tags: [], hidden: false, identitiesOnly: false,
      fieldSources: {}, configuredForwards: [], ...fields,
    },
  });
  await saveHost(dev, [{ id: blockedLogin, label: longAccountLabel, user: "unused", authMethod: "password" }]);
  await saveHost(prod);
  await saveHost(unassigned);
  await saveHost(blocked);
  await report("layeredRegister");
  const waitForLocalQuery = request => until(async () => (await snap()).pending.some(item =>
    item.id === request.operationId && item.kind === "approval" && item.summary?.runtime?.cap === "query" &&
    item.summary.runtime.resource.localTarget), "default local diagnostic approval");
  await waitForLocalQuery(await report("layeredLocalDefault"));
  await toastAction("拒绝");
  await waitForLocalQuery(await report("layeredLocalDefaultRejected"));
  await toastAction("本次允许");
  await report("layeredLocalDefaultApproved");
  const find = async () => (await snap()).agents.find(agent => agent.name === profile);
  const agent = await until(find, "isolated Agent identity");
  const edit = async (op, fields) => {
    const snapshot = await snap();
    await ipc("agent_edit", {
      revision: snapshot.revision,
      edit: { op, agent: agent.id, ...fields },
    });
  };
  const reviewEdit = async (op, fields) =>
    edit(op, { ...fields, preview: (await find()).permissionPreview });
  const select = (root, name) => [...root.querySelectorAll('[role="combobox"]')].find(trigger => {
    const label = trigger.getAttribute("aria-label") ?? trigger.getAttribute("aria-labelledby")?.split(" ")
      .map(id => document.getElementById(id)?.textContent.trim()).filter(Boolean).join(" ")
      ?? [...(trigger.labels ?? [])].map(label => label.textContent.trim()).join(" ");
    return label === name && trigger.getBoundingClientRect().width > 0;
  });
  const openOptions = async (root, name) => {
    const trigger = await until(() => {
      const current = select(root, name);
      return current && !current.disabled && current.getAttribute("aria-disabled") !== "true" && current;
    }, name);
    trigger.scrollIntoView({ block: "nearest" });
    trigger.focus();
    trigger.click();
    await sleep(180);
    if (trigger.getAttribute("aria-expanded") !== "true") {
      trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", code: "ArrowDown", bubbles: true }));
    }
    return until(() => document.getElementById(trigger.getAttribute("aria-controls")), "open " + name);
  };
  const choose = async (root, name, label) =>
    clickText('[role="option"]', label, await openOptions(root, name));
  async function checkPermissionHelp(root, name, phrase) {
    const trigger = await until(() => select(root, name), name);
    const description = document.getElementById(trigger.getAttribute("aria-describedby"));
    const row = trigger.closest('[data-slot="item"]');
    const help = row?.querySelector('[data-slot="item-title"] button[aria-label="关于「' + name + '」"]');
    if (!description?.textContent.includes(phrase) || description.getClientRects().length !== 0 || !help || help.tabIndex < 0) {
      throw Error("Expected a keyboard-accessible title icon and no inline help for " + name);
    }
    const findPopup = () => [...document.querySelectorAll('[data-slot="popover-content"]')]
      .find(popup => popup.getBoundingClientRect().width > 0 && popup.textContent.includes(phrase));
    if (findPopup()) throw Error("Help is expanded before interacting with " + name);
    help.scrollIntoView({ block: "nearest" });
    help.focus();
    if (!help.matches(":focus-visible")) help.click();
    await until(findPopup, "visible permission help " + name);
    help.click();
    await until(() => help.getAttribute("aria-expanded") === "false", "closed permission help " + name);
  }
  async function checkReadableAccountOption(root) {
    const name = "可用 SSH 账户";
    const trigger = await until(() => select(root, name), "account selector");
    const previousStyle = trigger.getAttribute("style");
    trigger.style.width = "150px";
    trigger.style.maxWidth = "150px";
    try {
      const list = await openOptions(root, name);
      const option = await until(() => text('[role="option"]', longAccountLabel + " · unused", list), "long account option");
      const popup = list.closest('[data-slot="select-content"]');
      const optionText = option.querySelector('[data-slot="select-item-text"]');
      if (!popup || popup.dataset.fitOptions !== "true" || !optionText) throw Error("No fitted dropdown for account options");
      const bounds = popup.getBoundingClientRect();
      const item = option.getBoundingClientRect();
      const range = document.createRange();
      range.selectNodeContents(optionText);
      const fragments = [...range.getClientRects()].filter(rect => rect.width > 1);
      if (!fragments.length || bounds.width <= trigger.getBoundingClientRect().width || fragments.some(rect =>
        rect.left < Math.max(0, bounds.left, item.left) - 1 ||
        rect.right > Math.min(innerWidth, bounds.right, item.right) + 1 ||
        rect.top < item.top - 1 || rect.bottom > item.bottom + 1)) {
        throw Error("Long account option is truncated by the dropdown or the viewport");
      }
      const selected = [...list.querySelectorAll('[role="option"]')].find(item => item.getAttribute("aria-selected") === "true");
      if (!selected) throw Error("No selected account in the dropdown");
      selected.click();
      await until(() => trigger.getAttribute("aria-expanded") === "false", "close long account menu");
    } finally {
      if (previousStyle == null) trigger.removeAttribute("style");
      else trigger.setAttribute("style", previousStyle);
    }
  }
  const visiblePanel = (root, title) => {
    const tab = text('[role="tab"]', title, root);
    return tab?.getAttribute("aria-selected") === "true" && document.getElementById(tab.getAttribute("aria-controls"));
  };
  const dialogButton = (label) => [...document.querySelectorAll('[role="dialog"]')].reverse()
    .find(modal => text("button", label, modal));
  async function checkCredentialRows() {
    const linked = { id: "d92c24cf-0cc4-4f47-9e3b-67a59c0cd195", label: "QA Linked Credential" };
    const free = { id: "17c3d170-0946-4a87-8f56-805310eba502", label: "QA Free Credential" };
    const hostScoped = "QA Host Credential";
    for (const fixture of [linked, free]) {
      await ipc("save_login_credential", {
        credential: { ...fixture, user: "fixture", authMethod: "password", identityFiles: [] },
      });
    }
    await saveHost("layered-credential-host", [], {
      primaryLoginLabel: hostScoped,
      credentialIds: [linked.id],
    });

    await settings();
    const modal = hasModal();
    await clickText('[role="tab"]', "SSH 凭证", modal);
    const root = await until(() => visiblePanel(modal, "SSH 凭证"), "SSH credentials page");
    const findRow = label => text(".credential-row-title", label, root)?.closest('[role="listitem"]');
    const findAction = (row, action) => row.querySelector(`button[id$="-${action}"]`);
    const reference = document.createElement("span");
    reference.style.color = "var(--oria-color-danger)";
    reference.hidden = true;
    root.append(reference);
    const danger = getComputedStyle(reference).color;
    reference.remove();

    let columns;
    for (const label of [free.label, linked.label, hostScoped]) {
      const row = await until(() => findRow(label), "credential row for " + label);
      const edit = findAction(row, "edit");
      const remove = findAction(row, "delete");
      const editBounds = edit?.getBoundingClientRect();
      const removeBounds = remove?.getBoundingClientRect();
      if (!editBounds?.width || !removeBounds?.width || editBounds.right > removeBounds.left) {
        throw Error("Missing or overlapping credential row actions for " + label);
      }
      const positions = [editBounds.left, removeBounds.left];
      columns ??= positions;
      if (positions.some((position, index) => Math.abs(position - columns[index]) > 1)) {
        throw Error("Credential action columns are misaligned for " + label);
      }
      const editIcon = getComputedStyle(edit.querySelector("svg"));
      const trashIcon = getComputedStyle(remove.querySelector("svg"));
      const opacity = Number(getComputedStyle(remove).opacity);
      if (editIcon.color === danger || trashIcon.color !== danger || (label === free.label ? opacity !== 1 : opacity <= 0 || opacity >= 1)) {
        throw Error("Incorrect credential action colors or disabled emphasis for " + label);
      }
    }

    const visibleTooltip = reason => [...document.querySelectorAll('[role="tooltip"][data-open]')]
      .find(popup => popup.getBoundingClientRect().width > 0 && popup.textContent.includes(reason));
    for (const [label, reason] of [[linked.label, "此凭证仍关联主机。"], [hostScoped, "此凭证随主机管理。"]]) {
      const row = findRow(label);
      const remove = findAction(row, "delete");
      if (remove.getAttribute("aria-disabled") !== "true" || remove.disabled || remove.tabIndex < 0) {
        throw Error("Blocked credential deletion must remain keyboard reachable for " + label);
      }
      const descriptors = remove.getAttribute("aria-describedby")?.split(" ") ?? [];
      if (!descriptors.some(id => document.getElementById(id)?.textContent.trim() === reason)) {
        throw Error("Credential delete explanation is missing its accessible association for " + label);
      }
      if (visibleTooltip(reason)) throw Error("Credential delete explanation is open before interaction");
      remove.scrollIntoView({ block: "nearest" });
      const hover = label === linked.label;
      const focusedAction = hover ? findAction(row, "edit") : remove;
      document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", code: "Tab", bubbles: true }));
      focusedAction.focus();
      if (document.activeElement !== focusedAction) throw Error("Cannot focus credential action for " + label);
      if (hover) {
        if (getComputedStyle(remove).pointerEvents === "none") throw Error("Linked delete action cannot receive pointer hover");
        const bounds = remove.getBoundingClientRect();
        const pointer = { clientX: bounds.x + bounds.width / 2, clientY: bounds.y + bounds.height / 2 };
        remove.dispatchEvent(new PointerEvent("pointerover", { ...pointer, pointerType: "mouse", bubbles: true }));
        remove.dispatchEvent(new MouseEvent("mouseenter", pointer));
        remove.dispatchEvent(new MouseEvent("mousemove", { ...pointer, bubbles: true }));
      }
      await until(() => visibleTooltip(reason), `${hover ? "hover" : "keyboard"} delete reason for ${label}`);
      focusedAction.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
      await until(() => !visibleTooltip(reason), "dismiss delete reason for " + label);
      if (!modal.hasAttribute("data-open") || !findRow(label)) throw Error("Dismissing credential help closed the settings dialog");
      remove.click();
      await sleep(100);
      if (!findRow(label)) throw Error("Blocked credential delete opened confirmation for " + label);
    }

    const removeFree = findAction(findRow(free.label), "delete");
    if (removeFree.disabled || removeFree.getAttribute("aria-disabled") === "true") {
      throw Error("Unlinked reusable credential deletion is disabled");
    }
    removeFree.click();
    await until(() => text("p", `删除「${free.label} · fixture」？`, root), "free credential deletion confirmation");
    await clickText("button", "取消", root);
    await until(() => findRow(free.label), "free credential retained after cancelling deletion");
    await closeModal();
  }
  await edit("hostVisibility", { ids: [dev, prod, unassigned], mode: "allow" });
  await edit("hostVisibility", { ids: [blocked], mode: "deny" });
  for (const host of [dev, prod]) {
    await reviewEdit("accountPolicy", { host, login: login(host), mode: "allow", makeDefault: true });
  }
  await reviewEdit("accountPolicy", { host: dev, login: blockedLogin, mode: "deny" });
  await edit("localDirectories", { paths: [downloads], add: true });
  try {
    await report("layeredAuthenticate");
    await toastAction("去认证");
    const password = await until(() => hasModal()?.querySelector('input[type="password"]'), "fixture credential");
    const { value } = await report("fixtureInput");
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(password, value);
    password.dispatchEvent(new Event("input", { bubbles: true }));
    (await until(() => hasModal()?.querySelector('input[type="checkbox"]'), "fixture remember credential")).click();
    await clickText("button", "连接", hasModal());
    (await until(() => [...document.querySelectorAll('[data-slot="toast"] button')]
      .find(button => button.textContent.includes("核对 SSH 主机")), "fixture host fingerprint")).click();
    await until(() => hasModal()?.querySelector("code.fingerprint"), "fingerprint dialog");
    const trust = [...hasModal().querySelectorAll("button")].find(button => button.textContent.includes("信任"));
    trust.click();
    await report("layeredAuthenticated");
    if (posixRemoteQA) {
      await report("layeredRequestDirectory");
      await toastAction("添加目录");
      await report("layeredDirectoryReady");
    }
    const approval = await report("layeredQuiet");
    const approvalCard = await until(() => [...document.querySelectorAll('[data-slot="toast"]')]
      .find(toast => toast.textContent.includes("fixture-once") && text("button", "本次允许", toast)), "high-risk command approval");
    const waiting = (await snap()).pending.filter(item => item.id === approval.operationId);
    if (waiting.length !== 1) throw Error("Expected one pending high-risk decision");
    await clickText("button", "本次允许", approvalCard);
    await report("layeredQuietApproved");
    await reviewEdit("fixedCommand", { host: dev, login: login(dev), argv: ["/usr/bin/printf", "fixed"], add: true });
    await report("layeredFixed");
    if (posixRemoteQA) {
      await report("layeredBuild");
      await report("layeredPrepareDelete");
      await toastAction("查看删除清单");
      const deletion = await until(() => hasModal()?.textContent.includes("remove-1.txt") && hasModal(), "batch delete manifest");
      if (!deletion.textContent.includes("remove-2.txt")) throw Error("Expected both batch targets in the same approval");
      await clickText("button", "删除这 2 项", deletion);
      await report("layeredDeleteApproved");
    }

    await settings();
    await clickText("[data-agent-id] button", profile);
    let editor = await panel();
    if (text("button", "配置完全托管", editor)) throw Error("Duplicate delegation shortcut is still visible");
    await clickText('[role="tab"]', "项目授权目录", editor);
    const directories = await until(() => visiblePanel(editor, "项目授权目录"), "project authorization directories");
    if (!directories.textContent.includes("此电脑") || !directories.textContent.includes(dev) ||
        !directories.textContent.includes(downloads)) {
      throw Error("Expected one authorization page to show local and SSH scopes");
    }
    const directoryCard = host => text(".agent-host-identity strong", host, directories)?.closest('[data-slot="item-group"]');
    for (const [host, expected] of [[unassigned, "尚未授权可用的 SSH 账户"], [blocked, "此主机禁止 Agent 访问"]]) {
      const card = directoryCard(host);
      if (!card?.textContent.includes(expected) || text("button", "添加目录", card)) {
        throw Error("Directory permissions must show the managed host and explain its current restriction: " + host);
      }
    }
    await reviewEdit("accountPolicy", { host: unassigned, login: login(unassigned), mode: "allow", makeDefault: true });
    await until(() => {
      const card = directoryCard(unassigned);
      return card && !card.textContent.includes("尚未授权可用的 SSH 账户")
        && text("button", "添加目录", card);
    }, "project-directory controls after granting the fixture account");
    await clickText('[role="tab"]', "此电脑", editor);
    const localSettings = await until(() => visiblePanel(editor, "此电脑"), "local operation settings");
    if (!localSettings.querySelector('[data-agent-permissions="local"]')) {
      throw Error("Expected independent local operation permissions");
    }
    const localAccessMode = await until(() => select(localSettings, "访问此电脑"), "default local access mode");
    if (!localAccessMode.textContent.includes("每次询问")) throw Error("Local access default must ask every time");
    await choose(localSettings, "访问此电脑", "允许");
    const localAccess = await until(() => dialogButton("允许"), "local access confirmation");
    if (!localAccess.textContent.includes("当前系统账户")) {
      throw Error("Local authorization must identify the system account scope");
    }
    await clickText("button", "允许", localAccess);
    await until(async () => (await find()).localAccess === "allow", "local access saved from settings");
    await edit("localDirectories", { paths: [localDirectory], add: true });
    await report("layeredLocalFiles");
    await report("layeredLocalDelete");
    await toastAction("查看删除清单");
    const localDelete = await until(() => {
      const review = dialogButton("删除这 2 项");
      return review?.textContent.includes("renamed.txt") && review;
    }, "local batch delete manifest");
    if (!localDelete.textContent.includes(localDeleteTarget)) {
      throw Error("The local deletion confirmation must cover both targets");
    }
    await clickText("button", "删除这 2 项", localDelete);
    await report("layeredLocalDeleteApproved");
    const localExec = await report("layeredLocalExec");
    await until(async () => (await snap()).pending.some(item => item.id === localExec.operationId &&
      item.summary?.runtime?.resource?.localTarget), "local command approval");
    await toastAction("本次允许");
    await report("layeredLocalExecApproved");
    if (!posixRemoteQA) await closeModal();
    await report("layeredLocalTerminalOpen");
    if (!posixRemoteQA) {
      const { command } = await report("layeredLocalTerminalStageManual");
      const draft = await until(() => {
        const input = document.querySelector(".shell-sticky [data-agent-draft]");
        return input?.value === command && input.getBoundingClientRect().width > 0 && input;
      }, "Windows PowerShell draft for manual submission");
      draft.focus();
      draft.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
      await until(() => {
        const blocks = [...document.querySelectorAll(".shell-block")]
          .filter(block => block.querySelector(".shell-command")?.textContent === "> " + command);
        return blocks.length === 1 && blocks[0].querySelector(".shell-output-text")?.textContent === "OriaSSH terminal OK";
      }, "Windows PowerShell output after submitting the draft with Enter");
    }
    await report("layeredLocalTerminalStage");
    if (!posixRemoteQA) {
      try {
        await until(() => {
          const draft = document.querySelector(".shell-sticky [data-agent-draft]");
          return draft?.value.includes("LOCAL-READY") && draft.getBoundingClientRect().width > 0;
        }, "Windows PowerShell draft next to the prompt");
      } catch (error) {
        const draft = document.querySelector("[data-agent-draft]");
        const panel = draft?.closest(".shell-transcript");
        throw Error(error.message + JSON.stringify({
          hasDraft: !!draft,
          inline: !!draft?.closest(".shell-sticky"),
          integrated: panel?.classList.contains("integrated"),
          fullScreen: panel?.hasAttribute("data-fullscreen"),
          width: draft?.getBoundingClientRect().width,
        }));
      }
    }
    await toastAction("本次允许");
    await report("layeredLocalTerminalExecuted");
    if (!posixRemoteQA) {
      await until(() => {
        const output = [...document.querySelectorAll(".shell-block .shell-output-text")]
          .find(block => block.textContent.includes("C007-LOCAL-READY"));
        return output && !output.textContent.includes("Write-Output");
      }, "Windows PowerShell result without a repeated command echo");
      await report("layeredLocalPasteInput");
      await toastAction("本次允许");
      await report("layeredLocalPasteTurn");
      const rawInput = await until(() => {
        const rows = document.querySelector(".xterm-rows");
        const input = rows?.closest(".xterm")?.querySelector("textarea");
        return rows?.textContent.includes("C007-PASTE-PROMPT") && !input?.readOnly && input;
      }, "PowerShell prompt with desktop input ownership");
      rawInput.focus();
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", "terminal-paste");
      rawInput.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
      await report("layeredLocalPastePending");
      rawInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, bubbles: true, cancelable: true }));
      await report("layeredLocalPasteComplete");
      await settings();
      await clickText("[data-agent-id] button", profile);
      editor = await panel();
      await clickText('[role="tab"]', "此电脑", editor);
    }
    const revokeSettings = await until(() => visiblePanel(editor, "此电脑"), "local operation settings for revocation");
    await choose(revokeSettings, "访问此电脑", "禁止");
    await until(async () => (await find()).localAccess === "deny", "local access revoked from settings");
    await report("layeredLocalRevoked");
    await clickText('[role="tab"]', "SSH 操作权限", editor);
    const ssh = await until(() => visiblePanel(editor, "SSH 操作权限"), "SSH settings panel");
    for (const title of ["默认权限", "主机权限", "账户权限"]) {
      if (!text('[role="tab"]', title, ssh)) throw Error("Missing settings level " + title);
    }
    await clickText('[role="tab"]', "默认权限", ssh);
    let defaults = await until(() => visiblePanel(ssh, "默认权限"), "default operation settings");
    await checkPermissionHelp(defaults, "设置方式", "统一设置使用默认操作权限");
    await checkPermissionHelp(defaults, "新增主机访问", "可用的 SSH 账户");
    const admission = await openOptions(defaults, "新增主机访问");
    for (const title of ["首次申请时询问", "自动显示主机", "默认禁止访问"]) {
      if (!text('[role="option"]', title, admission)) throw Error("Unclear new host choice: " + title);
    }
    await clickText('[role="option"]', "首次申请时询问", admission);
    await until(() => select(defaults, "新增主机访问")?.getAttribute("aria-expanded") === "false", "close new host choices");
    await clickText("button", "文件传输", defaults);
    const transfer = await until(() => {
      const group = text("button", "文件传输", defaults);
      return group?.getAttribute("aria-expanded") === "true" && document.getElementById(group.getAttribute("aria-controls"));
    }, "expanded transfer permissions");
    const transferModes = [...transfer.querySelectorAll('[role="combobox"]')]
      .map(trigger => trigger.getAttribute("aria-label")).sort();
    if (transferModes.join("/") !== ["上传到主机", "从主机下载"].sort().join("/")) {
      throw Error("Expected exactly one upload and one download permission: " + transferModes.join(", "));
    }
    if (/本机(?:传输|授权)目录/.test(transfer.textContent)) {
      throw Error("Expected file transfer controls to leave directory management on the authorization page");
    }
    await choose(defaults, "SSH 默认模式", "完全托管");
    const confirm = await until(() => dialogButton("完全托管"), "SSH delegation confirmation");
    if (!confirm.textContent.includes("tester") || !confirm.textContent.includes(dev)) {
      throw Error("Delegation confirmation must identify the affected host and SSH account");
    }
    await clickText("button", "完全托管", confirm);
    await until(async () => {
      const policy = await find();
      return policy.sshPreset === "full" && policy.softwarePreset === "highRisk";
    }, "SSH-only delegation saved from the settings modal");
    await report("layeredTrusted");
    if ((await snap()).pending.length) throw Error("Trusted build, test and download opened an approval");
    await reviewEdit("hostPreset", { host: prod, preset: "readOnly" });
    await reviewEdit("accountPermission", { host: dev, login: login(dev), cap: "terminalopen", mode: "deny" });
    await reviewEdit("hostPreset", { host: dev, preset: "full" });
    await reviewEdit("sshPreset", { preset: "prompt" });
    await report("layeredPrecise");
    await clickText('[role="tab"]', "账户权限", ssh);
    const accountSettings = await until(() => visiblePanel(ssh, "账户权限"), "account settings panel");
    await checkReadableAccountOption(accountSettings);
    const accountControls = await until(() => accountSettings.querySelector('[data-agent-permissions="account"]'), "account operation permissions");
    await clickText("button", "命令", accountControls);
    await clickText("button", "终端", accountControls);
    const accountCommand = await until(() => select(accountControls, "执行任意命令"), "direct execution selector");
    const accountTerminal = await until(() => select(accountControls, "打开终端"), "terminal creation selector");
    if (!accountCommand.textContent.includes("允许") || !accountTerminal.textContent.includes("禁止")) {
      throw Error("Account-level terminal denial must remain independent from host-level exec permission");
    }
    const custom = trigger => {
      const row = trigger?.closest('[data-slot="item"]');
      return row && text("small", "已自定义", row);
    };
    if (!accountCommand.textContent.includes("继承主机权限") || !custom(accountTerminal)) {
      throw Error("Permission rows must distinguish inherited host rules and explicit account overrides");
    }
    await choose(accountControls, "打开终端", "每次询问");
    await until(async () => {
      const account = (await find()).accountPolicies[dev]?.accounts.find(item => item.id === login(dev));
      return account?.modes.terminalopen === "ask" && custom(select(accountControls, "打开终端"));
    }, "change the account terminal setting");
    await choose(accountControls, "打开终端", "禁止");
    await until(async () => (await find()).accountPolicies[dev]?.accounts.find(item => item.id === login(dev))
      ?.modes.terminalopen === "deny", "restore fixture terminal denial");
    await clickText('[role="tab"]', "主机权限", ssh);
    await until(() => visiblePanel(ssh, "主机权限")?.querySelector('[data-agent-permissions="host"]'), "host operation settings");
    await clickText('[role="tab"]', "默认权限", ssh);
    defaults = await until(() => visiblePanel(ssh, "默认权限"), "default operation settings");
    await choose(defaults, "设置方式", "统一设置");
    const uniform = await until(() => dialogButton("切换为统一设置"), "unified permissions change preview");
    if (!uniform.textContent.includes(dev)) throw Error("Uniform policy preview must identify affected host");
    await clickText("button", "取消", uniform);
    await reviewEdit("softwarePreset", { preset: "readOnly" });
    await report("layeredSshOnly");
    await clickText("button", "恢复默认操作权限", defaults);
    const restore = await until(() => dialogButton("恢复默认操作权限"), "restore operation permissions review");
    await clickText("button", "恢复默认操作权限", restore);
    await until(async () => {
      const policy = await find();
      const account = policy.accountPolicies[dev]?.accounts.find(item => item.id === login(dev));
      return !policy.hostPresets[dev] && !account?.modes.terminalopen
        && policy.accountPolicies[dev]?.defaultLogin === login(dev)
        && (!posixRemoteQA || account.directories.length > 0);
    }, "restore removes operation overrides and preserves the account and directory");
    await closeModal();
    await saveHost(setup, [{ id: blockedLogin, label: "Other account", user: "unused", authMethod: "password" }]);
    const first = await report("layeredFirstProject");
    await toastAction("核对项目授权");
    const firstReview = await until(hasModal, "first-use project and account approval");
    if (firstReview.querySelector('[role="checkbox"],input[type="checkbox"]')
      || !text("button", "添加目录", firstReview) || !text("button", "拒绝", firstReview)
      || /npm|30 分钟/.test(firstReview.textContent)) throw Error("Incorrect project directory approval");
    const account = await until(() => firstReview.querySelector('[role="combobox"]'), "first-use SSH account selector");
    account.click();
    const choices = await until(() => document.getElementById(account.getAttribute("aria-controls")), "first-use account choices");
    await clickText('[role="option"]', "Other account · unused", choices);
    await clickText("button", "本次允许", firstReview);
    await until(async () => (await snap()).pending.some(item =>
      item.id === first.operationId && item.kind === "auth" && JSON.stringify(item.prompt).includes("unused")), "temporary operation waits on the selected account");
    await report("layeredFirstProjectCancel");
    if ((await find()).accountPolicies[setup]?.defaultLogin) throw Error("One-time project approval persisted an account");
    if ((await snap()).pending.length) throw Error("Unexpected pending policy decision");
    await checkCredentialRows();
  } finally {
    await ipc("clear_password", { id: dev, loginId: login(dev) });
  }
  await report("complete");
}
