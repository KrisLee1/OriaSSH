import type { PresetAction, ServiceTemplate } from "@/types";
import type { BuiltinServiceTemplate } from "./service-template-catalog";
import catalog from "./service-templates.json";
import { renderInvocation } from "./command-invocation";
import { hasServicePort } from "./command-variable-model";

type RecipeAction = Omit<PresetAction, "command"> & { command?: string };
type Recipe = BuiltinServiceTemplate & {
  direct?: { actions: RecipeAction[]; control: ServiceTemplate["control"] };
};
export const serviceRecipes = catalog as Recipe[];

export function directServiceTemplate(preset: BuiltinServiceTemplate): ServiceTemplate {
  const recipe = serviceRecipes.find((entry) => entry.id === preset.id)?.direct;
  if (!recipe) throw new Error("templateUnsupported");
  const ids = new Map(recipe.actions.map((action) => [action.id, crypto.randomUUID()]));
  const actions = recipe.actions.map((definition): PresetAction => {
    const action = structuredClone(definition);
    const invocation = action.kind === "start" && preset.launch
      ? structuredClone(preset.launch) : action.invocation;
    return {
      ...action,
      id: ids.get(action.id)!,
      command: invocation ? renderInvocation(invocation) : action.command!,
      invocation,
      servicePortVariable: hasServicePort(invocation?.script ?? action.command) ||
        invocation?.arguments.some((arg) => hasServicePort(arg.value)) || undefined,
    };
  });
  const control = structuredClone(recipe.control);
  if (control.statusProbe) control.statusProbe.actionId = ids.get(control.statusProbe.actionId)!;
  if (control.startActionId) control.startActionId = ids.get(control.startActionId)!;
  return {
    name: preset.name, category: preset.category, color: preset.color,
    icon: { kind: "builtin", value: preset.icon }, resource: preset.resource,
    port: preset.port, shell: "POSIX sh", actions, control,
  };
}
