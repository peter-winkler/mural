import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  Package,
  Library,
  Settings,
  ChevronLeft,
  ChevronRight,
  Terminal,
  Palette,
} from "lucide-react";

export type View = "workshop" | "library" | "creator" | "settings" | "dev-logs";

interface SidebarProps {
  activeView: View;
  onViewChange: (view: View) => void;
  isCollapsed: boolean;
  onToggleCollapse: () => void;
}

interface NavItem {
  id: View;
  label: string;
  icon: React.ReactNode;
}

const navItems: NavItem[] = [
  { id: "workshop", label: "Workshop", icon: <Package className="size-5" /> },
  { id: "library", label: "Library", icon: <Library className="size-5" /> },
  { id: "creator", label: "Creator", icon: <Palette className="size-5" /> },
  { id: "settings", label: "Settings", icon: <Settings className="size-5" /> },
  { id: "dev-logs", label: "Dev Logs", icon: <Terminal className="size-5" /> },
];

export function Sidebar({
  activeView,
  onViewChange,
  isCollapsed,
  onToggleCollapse,
}: SidebarProps) {
  return (
    <aside
      className={cn(
        "flex flex-col border-r border-border bg-surface transition-all duration-200",
        isCollapsed ? "w-14" : "w-40"
      )}
    >
      {/* Logo Area */}
      <div
        className={cn(
          "flex items-center border-b border-border px-3 h-14",
          isCollapsed ? "justify-center" : "gap-2"
        )}
      >
        <div className="flex size-8 items-center justify-center rounded-md bg-accent/20 text-accent">
          <Package className="size-4" />
        </div>
        {!isCollapsed && (
          <span className="text-sm font-semibold truncate">Mural</span>
        )}
      </div>

      {/* Navigation */}
      <nav className="flex-1 p-2 space-y-1">
        {navItems.map((item) => (
          <NavButton
            key={item.id}
            item={item}
            isActive={activeView === item.id}
            isCollapsed={isCollapsed}
            onClick={() => onViewChange(item.id)}
          />
        ))}
      </nav>

      {/* Collapse Toggle */}
      <div className="p-2 border-t border-border">
        <Button
          variant="ghost"
          size={isCollapsed ? "icon" : "default"}
          className={cn(
            "w-full text-foreground-muted hover:text-foreground",
            !isCollapsed && "justify-start"
          )}
          onClick={onToggleCollapse}
        >
          {isCollapsed ? (
            <ChevronRight className="size-4" />
          ) : (
            <>
              <ChevronLeft className="size-4" />
              <span className="text-xs">Collapse</span>
            </>
          )}
        </Button>
      </div>
    </aside>
  );
}

interface NavButtonProps {
  item: NavItem;
  isActive: boolean;
  isCollapsed: boolean;
  onClick: () => void;
}

function NavButton({ item, isActive, isCollapsed, onClick }: NavButtonProps) {
  const button = (
    <Button
      variant={isActive ? "default" : "ghost"}
      size={isCollapsed ? "icon" : "default"}
      className={cn(
        "w-full",
        !isCollapsed && "justify-start",
        !isActive && "text-foreground-secondary hover:text-foreground"
      )}
      onClick={onClick}
    >
      {item.icon}
      {!isCollapsed && <span>{item.label}</span>}
    </Button>
  );

  if (isCollapsed) {
    return (
      <Tooltip delayDuration={0}>
        <TooltipTrigger asChild>{button}</TooltipTrigger>
        <TooltipContent side="right">{item.label}</TooltipContent>
      </Tooltip>
    );
  }

  return button;
}
