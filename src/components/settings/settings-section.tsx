import { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { LucideIcon } from "lucide-react";

interface SettingsSectionProps {
  title: string;
  description?: string;
  icon?: LucideIcon;
  children: ReactNode;
  className?: string;
}

export function SettingsSection({
  title,
  description,
  icon: Icon,
  children,
  className,
}: SettingsSectionProps) {
  return (
    <div className={cn("space-y-4", className)}>
      <div className="flex items-center gap-3">
        {Icon && (
          <div className="flex size-10 items-center justify-center rounded-lg bg-accent/10">
            <Icon className="size-5 text-accent" />
          </div>
        )}
        <div>
          <h3 className="text-lg font-semibold">{title}</h3>
          {description && (
            <p className="text-sm text-foreground-muted">{description}</p>
          )}
        </div>
      </div>
      <div className="ml-[52px] space-y-4">{children}</div>
    </div>
  );
}

interface SettingsItemProps {
  label: string;
  description?: string;
  children: ReactNode;
  className?: string;
}

export function SettingsItem({
  label,
  description,
  children,
  className,
}: SettingsItemProps) {
  return (
    <div
      className={cn(
        "flex items-center justify-between gap-4 rounded-lg border border-border bg-surface px-5 py-4",
        className
      )}
    >
      <div className="space-y-1">
        <p className="text-sm font-medium">{label}</p>
        {description && (
          <p className="text-xs text-foreground-muted">{description}</p>
        )}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

interface SettingsGroupProps {
  children: ReactNode;
  className?: string;
}

export function SettingsGroup({ children, className }: SettingsGroupProps) {
  return (
    <div
      className={cn(
        "divide-y divide-border overflow-hidden rounded-lg border border-border",
        className
      )}
    >
      {children}
    </div>
  );
}

interface SettingsGroupItemProps {
  label: string;
  description?: string;
  children: ReactNode;
  className?: string;
}

export function SettingsGroupItem({
  label,
  description,
  children,
  className,
}: SettingsGroupItemProps) {
  return (
    <div
      className={cn(
        "flex items-center justify-between gap-4 bg-surface px-5 py-4",
        className
      )}
    >
      <div className="space-y-1">
        <p className="text-sm font-medium">{label}</p>
        {description && (
          <p className="text-xs text-foreground-muted">{description}</p>
        )}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}
