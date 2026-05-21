import { useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { cn } from "@/lib/utils";

interface CollapsibleSectionProps {
  title: string;
  defaultOpen?: boolean;
  /** localStorage key suffix for persisting open/closed state. */
  storageKey?: string;
  children: ReactNode;
  className?: string;
}

export function CollapsibleSection({
  title,
  defaultOpen = true,
  storageKey,
  children,
  className,
}: CollapsibleSectionProps) {
  const [isOpen, setIsOpen] = useState(() => {
    if (storageKey) {
      const stored = localStorage.getItem(`creator-section:${storageKey}`);
      if (stored !== null) return stored === "true";
    }
    return defaultOpen;
  });

  const toggle = () => {
    const next = !isOpen;
    setIsOpen(next);
    if (storageKey) {
      localStorage.setItem(`creator-section:${storageKey}`, String(next));
    }
  };

  return (
    <div className={cn("border-b border-border last:border-0", className)}>
      <button
        type="button"
        onClick={toggle}
        className="flex w-full items-center gap-2 px-4 py-2 text-left hover:bg-surface-hover transition-colors"
      >
        {isOpen
          ? <ChevronDown className="size-3 shrink-0 text-foreground-muted" />
          : <ChevronRight className="size-3 shrink-0 text-foreground-muted" />
        }
        <span className="text-xs font-medium uppercase tracking-wide text-foreground-muted">{title}</span>
      </button>
      {isOpen && (
        <div className="px-4 pb-4 pt-1 space-y-3">
          {children}
        </div>
      )}
    </div>
  );
}
