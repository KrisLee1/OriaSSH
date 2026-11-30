import type { ReactNode } from "react";
import { ChevronRightIcon } from "lucide-react";
import { Button } from "@/components/ui/button";

export const panelClassName =
  "settings-section-panel themed-surface gap-0 divide-y divide-border-strong/15 overflow-hidden rounded-xl";

export function SettingsSection({
  title,
  titleAccessory,
  children,
}: {
  title: string;
  titleAccessory?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="grid min-w-0 gap-2">
      {titleAccessory ? (
        <div className="flex min-w-0 items-center gap-1.5">
          <h3 className="settings-dialog-section-title">{title}</h3>
          {titleAccessory}
        </div>
      ) : <h3 className="settings-dialog-section-title">{title}</h3>}
      {children}
    </section>
  );
}

export function SettingsAction({
  icon,
  title,
  disabled = false,
  opensDialog = true,
  onClick,
}: {
  icon: ReactNode;
  title: string;
  disabled?: boolean;
  opensDialog?: boolean;
  onClick: () => void;
}) {
  return (
    <Button
      type="button"
      variant="ghost"
      className="settings-dialog-action h-auto w-full justify-start gap-3 rounded-none px-3 py-2.5 text-start whitespace-normal"
      aria-label={title}
      aria-haspopup={opensDialog ? "dialog" : undefined}
      disabled={disabled}
      onClick={onClick}
    >
      <span className="settings-dialog-action-icon">
        {icon}
      </span>
      <span className="min-w-0 flex-1">{title}</span>
      <ChevronRightIcon className="text-muted-foreground" aria-hidden="true" />
    </Button>
  );
}
