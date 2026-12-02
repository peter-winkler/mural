import { useState, useEffect } from "react";
import { cn } from "@/lib/utils";
import { CheckCircle, XCircle, Minus, Square, X, Loader2, User } from "lucide-react";
import type { View } from "./sidebar";
import type { AuthStatus } from "@/types/tauri";
import { isTilingWm } from "@/types/tauri";

interface HeaderProps {
  activeView: View;
  steamConnected: boolean;
  steamCmdInstalled: boolean;
  authStatus: AuthStatus;
  authUsername?: string | null;
  hasStoredCredentials?: boolean;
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
  steamConnected,
  steamCmdInstalled,
  authStatus,
  authUsername,
  hasStoredCredentials,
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
        {/* Status Indicators */}
        <StatusBadge
          label="Steam"
          connected={steamConnected}
        />
        <StatusBadge
          label="SteamCMD"
          connected={steamCmdInstalled}
        />
        <AuthBadge status={authStatus} username={authUsername} hasStoredCredentials={hasStoredCredentials} />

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

interface StatusBadgeProps {
  label: string;
  connected: boolean;
}

function StatusBadge({ label, connected }: StatusBadgeProps) {
  return (
    <div
      className={cn(
        "flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium",
        connected
          ? "bg-success/10 text-success"
          : "bg-error/10 text-error"
      )}
    >
      {connected ? (
        <CheckCircle className="size-3" />
      ) : (
        <XCircle className="size-3" />
      )}
      <span>{label}</span>
    </div>
  );
}

interface AuthBadgeProps {
  status: AuthStatus;
  username?: string | null;
  hasStoredCredentials?: boolean;
}

function AuthBadge({ status, username, hasStoredCredentials }: AuthBadgeProps) {
  const getStatusConfig = () => {
    switch (status) {
      case 'authenticated':
        return {
          icon: <User className="size-3" />,
          label: username || 'Logged In',
          className: 'bg-success/10 text-success',
          tooltip: username ? `Logged in as ${username}` : 'Authenticated with Steam',
        };
      case 'connecting':
        return {
          icon: <Loader2 className="size-3 animate-spin" />,
          label: 'Connecting...',
          className: 'bg-warning/10 text-warning',
          tooltip: 'Trying cached credentials...',
        };
      case 'waiting_for_2fa':
        return {
          icon: <Loader2 className="size-3 animate-spin" />,
          label: 'Awaiting 2FA',
          className: 'bg-warning/10 text-warning',
          tooltip: 'Approve login on Steam Mobile app',
        };
      case 'failed':
        return {
          icon: <XCircle className="size-3" />,
          label: 'Auth Failed',
          className: 'bg-error/10 text-error',
          tooltip: 'Authentication failed - check Settings',
        };
      case 'anonymous':
        return {
          icon: <User className="size-3" />,
          label: 'Anonymous',
          className: 'bg-foreground-muted/10 text-foreground-muted',
          tooltip: 'Anonymous mode - downloads require login',
        };
      case 'not_connected':
      default:
        // Show "Ready" if credentials are stored but not yet authenticated
        if (hasStoredCredentials && username) {
          return {
            icon: <User className="size-3" />,
            label: username,
            className: 'bg-success/10 text-success',
            tooltip: `Credentials ready for ${username} - will authenticate on first download`,
          };
        }
        return {
          icon: <XCircle className="size-3" />,
          label: 'Not Logged In',
          className: 'bg-foreground-muted/10 text-foreground-muted',
          tooltip: 'Configure Steam credentials in Settings',
        };
    }
  };

  const config = getStatusConfig();

  return (
    <div
      className={cn(
        "flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium cursor-help",
        config.className
      )}
      title={config.tooltip}
    >
      {config.icon}
      <span className="max-w-[100px] truncate">{config.label}</span>
    </div>
  );
}
