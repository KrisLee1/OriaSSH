import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { emptyHost } from "@/features/tunnels/rule-model";
import i18n from "@/i18n";
import type { AccountPolicy, Agent } from "./access";
import { AccountDelegation } from "./account-delegation";

const host = { ...emptyHost(), id: "fixture", name: "Projects", address: "host.invalid" };
const route = [{ name: host.name, user: "developer", address: host.address, port: 22 }];
function fixture(user: Partial<AccountPolicy> = {}, options: Partial<Agent> = {}): Agent {
  const account: AccountPolicy = {
    id: "login", user: "developer", configured: false, managed: false, serviceAccess: false, managedRoute: route,
    mode: "deny", transit: false, canDelegateTerminal: false, effectiveModes: {}, modes: {}, sources: {},
    fixedCommands: [], serviceActions: {}, directories: [], ...user,
  };
  return {
    id: "agent", name: "Fixture", supportsManagedAccounts: true, softwarePreset: "highRisk", sshPreset: "highRisk",
    hostPresets: {}, visibility: { fixture: { mode: "ask", explicit: false } },
    accountPolicies: { fixture: { configured: account.configured, defaultLogin: null, accounts: [account], services: [] } },
    effectiveGeneral: {}, sshDefaults: {}, effectiveHostDefault: "ask", unifiedSsh: false, permissionPreview: "p",
    exposedForwards: [], effectiveSsh: {}, localDirectories: [], localAccess: "ask", effectiveLocal: {},
    localModes: {}, localPreset: null, localFixedCommands: [], createOverride: null, generalModes: {}, hosts: {},
    ...options,
  };
}
function modeButton(agent: Agent) {
  return renderToStaticMarkup(<AccountDelegation agent={agent} host={host} account={agent.accountPolicies.fixture.accounts[0]}
    revision={4} saving={false} edit={vi.fn()} />);
}
describe("SSH account delegation", () => {
  beforeEach(async () => { await i18n.changeLanguage("zh-CN"); });
  it("offers delegation for an unused login but excludes denied, transit and unavailable routes", () => {
    expect(modeButton(fixture())).toContain('aria-checked="false"');
    expect(modeButton(fixture())).toContain('role="switch"');
    expect(modeButton(fixture({ configured: true }))).toBe("");
    expect(modeButton(fixture({ configured: true, mode: "allow", transit: true }))).toBe("");
    expect(modeButton(fixture({ managedRoute: null }))).toBe("");
    expect(modeButton(fixture({}, { visibility: { fixture: { mode: "deny", explicit: true } } }))).toBe("");
  });
  it("keeps legacy/custom policies distinct from account-specific delegation", () => {
    expect(modeButton(fixture({}, { supportsManagedAccounts: false }))).toBe("");
    expect(modeButton(fixture({}, { sshPreset: "readOnly" }))).toContain('aria-checked="false"');
    const current = modeButton(fixture({ configured: true, mode: "allow", managed: true }));
    expect(current).toContain("完全托管");
    expect(current).toContain('aria-checked="true"');
  });
});
