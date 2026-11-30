import type {
  CommandInvocation,
  ServiceTemplate,
  RemoteService,
} from "@/types";
import { renderInvocation } from "./command-invocation";
import { hasServicePort } from "./command-variable-model";
import { allowUnloadedSystemdUnit } from "./systemd-service";
import { directServiceTemplate, serviceRecipes } from "./direct-service-templates";
export const serviceTemplateCategories = [
  "development",
  "inference",
  "desktop",
  "generic",
  "web",
  "containers",
  "databases",
  "caches",
  "messaging",
  "observability",
  "storage",
] as const;
export type ServiceTemplateCategory =
  (typeof serviceTemplateCategories)[number];
// Picker groups are presentation only; services retain their original category.
export const serviceTemplateGroups = [
  ...serviceTemplateCategories,
  "systemd",
] as const;
export type ServiceTemplateGroup = (typeof serviceTemplateGroups)[number];
export interface BuiltinServiceTemplate {
  category: ServiceTemplateCategory;
  id: string;
  name: string;
  nameKey?: string;
  resource: string;
  manager: "direct" | "systemdUser" | "systemdSystem" | "docker";
  color: string;
  icon: string;
  source: string;
  launch?: CommandInvocation;
  port?: number;
}
export const builtinServiceTemplates: BuiltinServiceTemplate[] = serviceRecipes.map(
  ({ direct, ...preset }) => ({
    ...preset,
    launch: direct?.actions.find((action) => action.kind === "start")?.invocation ?? preset.launch,
  }),
);
export function localizedServiceTemplates(
  translate: (key: string) => string,
): BuiltinServiceTemplate[] {
  return builtinServiceTemplates.map((preset) => ({
    ...preset,
    name: preset.nameKey ? translate(preset.nameKey) : preset.name,
  }));
}
export function applyLaunchTemplate(
  base: ServiceTemplate,
  preset: BuiltinServiceTemplate | undefined,
  invocation: CommandInvocation | undefined,
): ServiceTemplate {
  if (!preset) return base;
  if (preset.manager === "direct")
    return directServiceTemplate({
      ...preset,
      launch: invocation || preset.launch,
    });
  const result: ServiceTemplate = {
    ...base,
    name: preset.name,
    category: preset.category,
    color: preset.color,
    icon: { kind: "builtin", value: preset.icon },
    port: preset.port,
    actions: base.actions.map((a) => ({ ...a })),
  };
  if (preset.manager.startsWith("systemd")) result.control = { ...result.control, checkAfterActions: true };
  if (!invocation) return result;
  const command = renderInvocation(invocation);
  const servicePortVariable = (hasServicePort(invocation.script) ||
    invocation.arguments.some((arg) => hasServicePort(arg.value))) || undefined;
  for (const action of result.actions) {
    if (action.kind === "start" || action.kind === "restart") {
      action.invocation = structuredClone(invocation);
      action.command = command;
      action.servicePortVariable = servicePortVariable;
      action.systemdLaunch = { unit: base.resource, mode: "transient" };
    } else if (action.kind === "status") {
      action.command = allowUnloadedSystemdUnit(action.command);
    }
  }
  return result;
}

// Replace the editable template as a whole; identity, references and permission
// belong to the existing service and must not be imported from a recipe.
export function fillServiceTemplate(
  draft: RemoteService,
  template: ServiceTemplate,
): RemoteService {
  return {
    ...draft,
    name: template.name || template.resource,
    port: draft.port ?? template.port ?? null,
    category: template.category ?? "other",
    color: template.color ?? null,
    icon: template.icon ? structuredClone(template.icon) : null,
    actions: structuredClone(template.actions),
    control: structuredClone(template.control),
  };
}

export function groupServiceTemplates(
  options: BuiltinServiceTemplate[],
  query: string,
  categoryNames: Record<ServiceTemplateGroup, string>,
) {
  const words = query
    .trim()
    .normalize("NFKC")
    .toLocaleLowerCase()
    .split(/\s+/)
    .filter(Boolean);
  return serviceTemplateGroups
    .map((category) => ({
      category,
      name: categoryNames[category],
      templates: options.filter((template) => {
        const group =
          template.manager === "systemdUser" ||
          template.manager === "systemdSystem"
            ? "systemd"
            : template.category;
        if (group !== category) return false;
        const text =
          `${template.name} ${template.id} ${template.resource} ${categoryNames[category]} ${categoryNames[template.category]}`
            .normalize("NFKC")
            .toLocaleLowerCase();
        return words.every((word) => text.includes(word));
      }),
    }))
    .filter((group) => group.templates.length > 0);
}

export function serviceCategory(
  service: Pick<RemoteService, "category" | "name" | "icon">,
): string {
  if (
    service.category === "other" ||
    serviceTemplateCategories.includes(
      service.category as ServiceTemplateCategory,
    )
  )
    return service.category!;
  const byName = builtinServiceTemplates.find(
    (preset) =>
      preset.name.toLocaleLowerCase() ===
      service.name.trim().toLocaleLowerCase(),
  );
  if (byName) return byName.category;
  const candidates = builtinServiceTemplates.filter(
    (preset) =>
      service.icon?.kind === "builtin" && preset.icon === service.icon.value,
  );
  const categories = new Set(candidates.map((preset) => preset.category));
  return categories.size === 1 ? candidates[0].category : "other";
}
export function groupServices(services: RemoteService[]) {
  return [...serviceTemplateCategories, "other"]
    .map((category) => ({
      category,
      services: services.filter(
        (service) => serviceCategory(service) === category,
      ),
    }))
    .filter((group) => group.services.length);
}
