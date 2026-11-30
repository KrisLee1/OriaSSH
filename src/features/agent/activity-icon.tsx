import type { Snapshot } from "@/types";
import { HostIcon } from "@/features/hosts/host-icon";
import { ConnectionIcon } from "@/features/tunnels/connection-icon";
import { localForwardServiceIds } from "@/features/tunnels/canvas-creation";
import { serviceHostIds } from "@/features/commands/service-target";

export type ActivityTarget = {
  kind: "host" | "service" | "forward";
  id: string;
};

export function activityResourceIcon(
  workspace: Snapshot,
  target?: ActivityTarget | null,
) {
  if (!target) return;
  if (target.kind === "host") {
    const host = workspace.hosts.find((h) => h.id === target.id);
    if (host) return <HostIcon appearance={host.appearance} />;
    return;
  }
  const services = workspace.services ?? [];
  if (target.kind === "service") {
    const service = services.find((s) => s.id === target.id);
    if (service)
      return (
        <ConnectionIcon
          icon={service.icon ?? { kind: "builtin", value: "boxes" }}
          color={service.color ?? null}
        />
      );
    return;
  }
  const rule = workspace.rules.find((r) => r.id === target.id);
  if (!rule) return;
  const host =
    rule.kind === "L" && workspace.hosts.find((h) => h.id === rule.hostId);
  if (host) {
    const eligible = services.filter((service) =>
      serviceHostIds(service, workspace).includes(host.id),
    );
    const linked = localForwardServiceIds(host, [rule], eligible).get(rule.id);
    const service = eligible.find((s) => s.id === linked);
    if (service)
      return (
        <ConnectionIcon
          icon={service.icon ?? null}
          color={service.color ?? null}
        />
      );
  }
  return <ConnectionIcon icon={rule.icon} color={rule.color} />;
}
