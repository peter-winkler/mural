import { ReactNode } from "react";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar, type View } from "./sidebar";
import { Header } from "./header";
import { NowPlayingBar } from "./now-playing-bar";
import type { AuthStatus } from "@/types/tauri";

interface WallpaperInfo {
  id: string;
  title: string;
  author?: string;
  previewUrl?: string;
}

interface AppShellProps {
  children: ReactNode;
  activeView: View;
  onViewChange: (view: View) => void;
  sidebarCollapsed: boolean;
  onToggleSidebar: () => void;
  steamConnected: boolean;
  steamCmdInstalled: boolean;
  authStatus: AuthStatus;
  authUsername?: string | null;
  hasStoredCredentials?: boolean;
  currentWallpaper: WallpaperInfo | null;
  isPlaying: boolean;
  isFavorite?: boolean;
  onPlay: () => void;
  onPause: () => void;
  onStop: () => void;
  onRandom: () => void;
  onToggleFavorite?: () => void;
  onOpenCommandPalette?: () => void;
}

export function AppShell({
  children,
  activeView,
  onViewChange,
  sidebarCollapsed,
  onToggleSidebar,
  steamConnected,
  steamCmdInstalled,
  authStatus,
  authUsername,
  hasStoredCredentials,
  currentWallpaper,
  isPlaying,
  isFavorite,
  onPlay,
  onPause,
  onStop,
  onRandom,
  onToggleFavorite,
  onOpenCommandPalette,
}: AppShellProps) {
  return (
    <TooltipProvider>
      <div className="flex h-screen w-screen bg-background overflow-hidden">
        {/* Sidebar */}
        <Sidebar
          activeView={activeView}
          onViewChange={onViewChange}
          isCollapsed={sidebarCollapsed}
          onToggleCollapse={onToggleSidebar}
        />

        {/* Main Area */}
        <div className="flex flex-col flex-1 min-w-0">
          {/* Header */}
          <Header
            activeView={activeView}
            steamConnected={steamConnected}
            steamCmdInstalled={steamCmdInstalled}
            authStatus={authStatus}
            authUsername={authUsername}
            hasStoredCredentials={hasStoredCredentials}
            onOpenCommandPalette={onOpenCommandPalette}
          />

          {/* Content */}
          <main className="flex-1 overflow-hidden pl-4">
            {children}
          </main>

          {/* Now Playing Bar */}
          <NowPlayingBar
            wallpaper={currentWallpaper}
            isPlaying={isPlaying}
            isFavorite={isFavorite}
            onPlay={onPlay}
            onPause={onPause}
            onStop={onStop}
            onRandom={onRandom}
            onToggleFavorite={onToggleFavorite}
          />
        </div>
      </div>
    </TooltipProvider>
  );
}

export type { View, WallpaperInfo };
