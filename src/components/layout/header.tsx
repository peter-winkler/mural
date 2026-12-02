import { useState, useEffect } from "react";
import { cn } from "@/lib/utils";
import { Minus, Square, X, Loader2, User, AlertTriangle } from "lucide-react";
import type { View } from "./sidebar";
import type { SteamStatus } from "@/types/tauri";
import { isTilingWm } from "@/types/tauri";

interface HeaderProps {
  activeView: View;
  steam: SteamStatus | null;
  onOpenSettings: () => void;
}

const viewTitles: Record<View, string> = {
  library: "Library",
  discover: "Discover",
  studio: "Studio",
  settings: "Settings",
  "dev-logs": "Settings › Developer logs",
};

// Window control functions for Tauri
const windowControls = {
  minimize: async () => {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().minimize();
  },
  toggleMaximize: async () => {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().toggleMaximize();
  },
  close: async () => {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().close();
  },
};

export function Header({
  activeView,
  steam,
  onOpenSettings,
}: HeaderProps) {
  const [showWindowControls, setShowWindowControls] = useState(true);

  // Detect tiling WM on mount
  useEffect(() => {
    isTilingWm().then((isTiling) => {
      setShowWindowControls(!isTiling);
    }).catch(() => {
      // If detection fails, show controls by default
      setShowWindowControls(true);
    });
  }, []);

  return (
    <header
      className="flex items-center justify-between h-10 px-4 border-b border-border bg-surface"
      data-tauri-drag-region
    >
      <div className="flex items-center gap-3" data-tauri-drag-region>
        <h1 className="text-sm font-semibold" data-tauri-drag-region>{viewTitles[activeView]}</h1>
      </div>

      <div className="flex items-center gap-3">
        <SteamBadge steam={steam} onClick={onOpenSettings} />

        {/* Window Controls - hidden on tiling WMs */}
        {showWindowControls && (
          <div className="flex items-center ml-2 -mr-2">
            <button
              onClick={windowControls.minimize}
              className="flex items-center justify-center w-10 h-10 hover:bg-surface-hover transition-colors"
              title="Minimize"
            >
              <Minus className="size-4 text-foreground-muted" />
            </button>
            <button
              onClick={windowControls.toggleMaximize}
              className="flex items-center justify-center w-10 h-10 hover:bg-surface-hover transition-colors"
              title="Maximize"
            >
              <Square className="size-3 text-foreground-muted" />
            </button>
            <button
              onClick={windowControls.close}
              className="flex items-center justify-center w-10 h-10 hover:bg-error/80 hover:text-white transition-colors"
              title="Close"
            >
              <X className="size-4 text-foreground-muted hover:text-white" />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}

/** One badge for Mural's Steam account; opens Settings. */
function SteamBadge({ steam, onClick }: { steam: SteamStatus | null; onClick: () => void }) {
  const signingIn = steam && ["connecting", "approve", "code"].includes(steam.sign_in.state);
  const config = !steam
    ? { icon: <Loader2 className="size-3 animate-spin" />, label: "Steam", className: "bg-foreground-muted/10 text-foreground-muted", tooltip: "Checking Steam…" }
    : signingIn
      ? { icon: <Loader2 className="size-3 animate-spin" />, label: "Steam · signing in", className: "bg-warning/10 text-warning", tooltip: "Finish signing in in Settings" }
      : steam.account && steam.expired
        ? { icon: <AlertTriangle className="size-3" />, label: "Steam · sign in again", className: "bg-warning/10 text-warning", tooltip: `The session for ${steam.account} expired` }
        : steam.account
          ? { icon: <User className="size-3" />, label: `Steam · ${steam.account}`, className: "bg-success/10 text-success", tooltip: `Signed in as ${steam.account}` }
          : { icon: <User className="size-3" />, label: "Steam · sign in", className: "bg-foreground-muted/10 text-foreground-muted", tooltip: "Sign in to Steam to download wallpapers" };
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn("flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium hover:opacity-80", config.className)}
      title={config.tooltip}
      aria-label={config.tooltip}
    >
      {config.icon}
      <span className="max-w-[160px] truncate">{config.label}</span>
    </button>
  );
}
