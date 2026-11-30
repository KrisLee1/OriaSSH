import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import catalog from "../../../src-tauri/src/agent_cli_commands.rs?raw";
import zh from "@/public/locales/zh-CN/tunnel.json";
import files from "@/public/locales/zh-CN/files.json";
import { activityCaption, requestAction, runtimeAction } from "./activity-caption";
import { ActivityLine } from "./activity-line";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: translate }) }));

function translate(key: string, options?: {object: string}) {
  const parts = key.split(":");
  let value: unknown = parts[0] === "files" ? files : zh;
  for (const part of parts.at(-1)!.split(".")) {
    value = (value as Record<string, unknown>)?.[part];
  }
  if (typeof value !== "string") throw Error("Missing translation for " + key);
  return value.replace("{{object}}", options?.object ?? "");
}

describe("agent activity descriptions", () => {
  it("names every command in the CLI help for both running and completed activities", () => {
    const verbs = new Set(["version"]);
    for (const [, usage] of catalog.matchAll(/^    \("[^"]+", "[^"]+", "([^"]+)"\),$/gm)) {
      for (const line of usage.split("\\n")) {
        const verb = line.match(/^[a-z-]+(?: [a-z][a-z-]*(?= |$))*/)?.[0];
        if (verb) verbs.add(verb);
      }
    }
    expect(verbs.size).toBeGreaterThan(70);
    for (const verb of verbs) {
      expect(activityCaption(verb, undefined, translate), verb).toBeTruthy();
      expect(activityCaption(verb, "completed", translate), verb).not.toBe("操作已完成");
    }
  });

  it("uses the actual outcome and keeps command syntax out of the title", () => {
    expect(activityCaption("forward list", "completed", translate)).toBe("已获取转发列表");
    expect(activityCaption("canvas local move", "completed", translate)).toBe("已调整布局");
    expect(activityCaption("task wait", undefined, translate)).toBe("等待任务执行");
    expect(activityCaption("task wait", "waiting", translate)).toBe("等待任务执行");
    expect(activityCaption("task wait", "completed", translate)).toBe("已获取任务结果");
    expect(activityCaption("canvas move", "denied", translate)).toBe("操作被拒绝");
    expect(activityCaption("canvas move", "failed", translate)).toBe("操作失败");
  });

  it("distinguishes credential prompts and host changes from generic approval", () => {
    const auth = renderToStaticMarkup(createElement(ActivityLine, {
      waitingFor: "authentication",
      target: "开发机",
    }));
    expect(auth).toContain('title="需认证 开发机"');
    expect(auth).not.toContain("等待确认");

    const host = renderToStaticMarkup(createElement(ActivityLine, {
      waitingFor: "approval",
      target: zh.agentAccess.host,
    }));
    expect(host).toContain('title="等待确认 修改主机配置"');
  });

  it("names the scope and requested action across shared notifications and pending cards", () => {
    const pending = { id: "request", name: "Builder", risk: "normal" } as const;
    expect(translate(requestAction({ ...pending, kind: "hosts", readScope: "hosts" })))
      .toBe("授权查看主机列表");
    expect(translate(requestAction({ ...pending, kind: "hosts", readScope: "forwardStatus" })))
      .toBe("授权查看转发状态");
    expect(translate(requestAction({ ...pending, kind: "auth", prompt: { nonce: "x", fingerprint: "fingerprint" } })))
      .toBe("需核对主机指纹");
    expect(translate(requestAction({
      ...pending,
      kind: "approval",
      summary: { sharedHosts: [], affected: null, target: null, changes: { service: { name: "Test" } } },
    }))).toBe("创建服务配置");
    expect(translate(requestAction({
      ...pending,
      kind: "approval",
      summary: { sharedHosts: [], affected: null, target: null, changes: { delete: { kind: "forward", id: "forward" } } },
    }))).toBe("删除转发配置");
    expect(translate(runtimeAction({ cap: "terminalsend", route: [], resource: { name: "", terminalAction: "stage" } })))
      .toBe("预填终端命令");
    expect(translate(runtimeAction({ cap: "terminalexecute", route: [], resource: { name: "", terminalAction: "execute", input: { key: "enter" } } })))
      .toBe("向终端发送按键");
    expect(renderToStaticMarkup(createElement(ActivityLine, { waitingFor: "transferConflict", verb: "transfer upload" })))
      .toContain('title="文件冲突"');
  });
});
