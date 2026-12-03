import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";
import { Modal, ModalActions } from "@/components/tunnel-form";
import type { Host } from "@/types";
import type { AccountPolicy, Agent } from "./access";

type Edit = (op: string, fields: Record<string, unknown>, revision?: number) => Promise<boolean>;
interface Target { host: Host; account: AccountPolicy; name: string }

function inheritedFull(agent: Agent, host: Host) {
  const preset = agent.unifiedSsh ? agent.sshPreset : agent.hostPresets[host.id] ?? agent.sshPreset;
  return preset === "full";
}

export function AccountDelegation({ agent, host, account, revision, saving, edit }: {
  agent: Agent; host: Host; account: AccountPolicy; revision?: number; saving: boolean; edit: Edit;
}) {
  const { t } = useTranslation("tunnel");
  const [review, setReview] = useState<{ enabled: boolean; revision: number; preview: string; target: Target }>();
  const cancel = useRef<HTMLButtonElement>(null);
  const id = useId();
  const canEnable = agent.visibility[host.id] && agent.visibility[host.id].mode !== "deny"
    && !account.transit && !!account.managedRoute?.length
    && (!account.configured || account.mode === "allow" || (account.mode === "ask" && account.serviceAccess));
  if (!agent.supportsManagedAccounts || (!account.managed && !canEnable)) return null;
  const title = t("agentAccess.presets.full");
  function open(enabled: boolean) {
    if (revision == null) return;
    const sameUser = agent.accountPolicies[host.id]?.accounts.filter(a => a.user === account.user) ?? [];
    let name = account.user + "@" + host.name;
    if (sameUser.length > 1) {
      const uniqueLabel = account.label && sameUser.filter(a => a.label === account.label).length === 1;
      name += " · " + (uniqueLabel ? account.label : account.id);
    }
    setReview({ enabled, revision, preview: agent.permissionPreview, target: { host, account, name } });
  }
  return <>
    <Item>
      <ItemContent><ItemTitle><label htmlFor={id}>{title}</label></ItemTitle>
        {account.managedRouteChanged && <ItemDescription>{t("agentAccess.errors.managed_route_changed")}</ItemDescription>}
      </ItemContent>
      <ItemActions>
        {account.managedRouteChanged && canEnable && <Button size="sm" variant="outline" disabled={saving || revision == null}
          onClick={() => open(true)}>{t("confirm", { ns: "files" })}</Button>}
        <Switch id={id} checked={account.managed} disabled={saving || revision == null}
          onCheckedChange={open} />
      </ItemActions>
    </Item>
    {review && <Modal title={review.enabled ? title : t("agentAccess.simpleClearManaged")}
      description={agent.name + " · " + review.target.name} initialFocus={cancel} close={() => setReview(undefined)}>
      <p className="break-all text-sm"><bdi>{review.target.account.managedRoute?.map(
        hop => hop.user + "@" + hop.address + ":" + hop.port).join(" → ") || review.target.name}</bdi></p>
      <p className="text-sm">{review.enabled ? t("agentAccess.simpleManagedRisk", { agent: agent.name, target: review.target.name })
        : inheritedFull(agent, host) ? t("agentAccess.simpleInheritedFull") : t("agentAccess.simpleBaseHint")}</p>
      {review.enabled && !review.target.account.configured && <p className="text-sm">{t("agentAccess.simpleAddAccount")}</p>}
      <ModalActions>
        <Button ref={cancel} variant="ghost" onClick={() => setReview(undefined)}>{t("cancel")}</Button>
        <Button disabled={saving} variant={review.enabled ? "destructive" : "default"} onClick={async () => {
          const changed = await edit("managedAccount", { agent: agent.id, host: review.target.host.id,
            login: review.target.account.id, enabled: review.enabled, preview: review.preview }, review.revision);
          if (changed || revision !== review.revision) setReview(undefined);
        }}>{t("confirm", { ns: "files" })}</Button>
      </ModalActions>
    </Modal>}
  </>;
}
