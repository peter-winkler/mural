import { ReactNode } from "react";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar, type View } from "./sidebar";
import { Header } from "./header";
import { NowPlayingBar } from "./now-playing-bar";
import type { SteamStatus } from "@/types/tauri";

interface WallpaperInfo {
  id: string;
  title: string;
  author?: string;
  previewUrl?: string;
  /** Which renderer is drawing it. */
  engine?: "native" | "wallpaper_engine";
}

interface AppShellProps {
  children: ReactNode;
  activeView: View;
  onViewChange: (view: View) => void;
  sidebarCollapsed: boolean;
  onToggleSidebar: () => void;
  steam: SteamStatus | null;
  currentWallpaper: WallpaperInfo | null;
  isPlaying: boolean;
  isFavorite?: boolean;
  onPlay: () => void;
  onPause: () => void;
  onStop: () => void;
  onRandom: () => void;
  onToggleFavorite?: () => void;
}

export function AppShell({
  children,
  activeView,
  onViewChange,
  sidebarCollapsed,
  onToggleSidebar,
  steam,
  currentWallpaper,
  isPlaying,
  isFavorite,
  onPlay,
  onPause,
  onStop,
  onRandom,
  onToggleFavorite,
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
            steam={steam}
            onOpenSettings={() => {
              onViewChange("settings");
              // Views stay mounted; wait for Settings to show, then jump to the account.
              setTimeout(() => document.getElementById("steam-account")?.scrollIntoView({ behavior: "smooth", block: "start" }), 60);
            }}
          />

          {/* Content */}
          <main className="flex-1 overflow-hidden">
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
