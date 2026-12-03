import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import i18n from "@/i18n";
import { emptyHost, emptyRule } from "@/features/tunnels/rule-model";
import { HostDeleteDialog } from "./host-delete-dialog";

vi.mock("@/components/tunnel-form", async (original) => ({
  ...(await original<typeof import("@/components/tunnel-form")>()),
  Modal: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));

it("distinguishes deleting an owned service from removing a surviving service's forward through a jump host", () => {
  const html = renderToStaticMarkup(<HostDeleteDialog
    host={{ ...emptyHost(), id: "jump", name: "Jump host" }}
    impact={{
      active: false,
      rules: [{ ...emptyRule("destination"), id: "routed", name: "Via jump host" }],
      services: [
        { id: "local", name: "Jump host service", revision: "1", remove: true },
        { id: "remote", name: "Destination service", revision: "2", remove: false },
      ],
    }}
    busy={false} canConfirm error="" close={() => {}} confirm={() => {}}
  />);
  const groups = [...html.matchAll(/<section\b[^>]*class="host-delete-rules host-delete-service-list"[^>]*>([\s\S]*?)<\/section>/g)]
    .map(match => match[1]);
  expect(groups).toHaveLength(2);
  expect(groups[0]).toContain(i18n.t("deleteHostServices", { ns: "tunnel" }));
  expect(groups[0]).toContain("Jump host service");
  expect(groups[0]).not.toContain("Destination service");
  expect(groups[1]).toContain(i18n.t("servicesLosingForwards", { ns: "tunnel" }));
  expect(groups[1]).toContain("Destination service");
});
