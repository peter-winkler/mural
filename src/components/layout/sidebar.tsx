import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  Compass,
  Package,
  Library,
  Settings,
  ChevronLeft,
  ChevronRight,
  Palette,
} from "lucide-react";

/** Library: what you have. Discover: where you find more. Studio: what you
 * make. Dev logs are a Settings sub-page, not a sidebar destination. */
export type View = "library" | "discover" | "studio" | "settings" | "dev-logs";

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
  { id: "library", label: "Library", icon: <Library className="size-5" /> },
  { id: "discover", label: "Discover", icon: <Compass className="size-5" /> },
  { id: "studio", label: "Studio", icon: <Palette className="size-5" /> },
  { id: "settings", label: "Settings", icon: <Settings className="size-5" /> },
];

/** The sidebar item that owns a view (dev logs live under Settings). */
export function navOwner(view: View): View {
  return view === "dev-logs" ? "settings" : view;
}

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
            isActive={navOwner(activeView) === item.id}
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
