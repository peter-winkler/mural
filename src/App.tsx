import { useState, useEffect, useCallback, useRef } from "react";
import { AppShell, type View, type WallpaperInfo, CommandPalette } from "@/components/layout";
import { useSidebar } from "@/hooks/use-sidebar";
import { useGtkTheme } from "@/hooks/useGtkTheme";
import {
  checkSteamInstallation,
  checkSteamcmdInstallation,
  isWallpaperRunning,
  getCurrentWallpaper,
  detectRunningWallpaper,
  pauseWallpaper,
  resumeWallpaper,
  stopWallpaper,
  getWorkshopDetails,
  getSteamAuthStatus,
  type AuthStatus,
} from "./types/tauri";

// Views
import { WorkshopView } from "@/components/workshop";
import { LibraryView } from "@/components/library";
import { SettingsView } from "@/components/settings";
import { DevLogsView } from "@/components/dev-logs";

function App() {
  // View state
  const [currentView, setCurrentView] = useState<View>("workshop");

  // System status
  const [steamInstalled, setSteamInstalled] = useState(false);
  const [steamcmdInstalled, setSteamcmdInstalled] = useState(false);
  const [statusChecked, setStatusChecked] = useState(false);

  // Auth status
  const [authStatus, setAuthStatus] = useState<AuthStatus>('not_connected');
  const [authUsername, setAuthUsername] = useState<string | null>(null);
  const [hasStoredCredentials, setHasStoredCredentials] = useState(false);

  // Sidebar state
  const { isCollapsed, toggle: toggleSidebar } = useSidebar();

  // Load GTK theme colors
  useGtkTheme();

  // Wallpaper state
  const [isPlaying, setIsPlaying] = useState(false);
  const [currentWallpaper, setCurrentWallpaper] = useState<WallpaperInfo | null>(null);
  const [wallpaperPath, setWallpaperPath] = useState<string | null>(null);
  const workshopInfoCache = useRef<Map<string, WallpaperInfo>>(new Map());

  // Extract workshop ID from path (e.g., .../workshop/content/431960/1234567890/...)
  const extractWorkshopId = useCallback((path: string): string | null => {
    // Workshop paths typically contain: /workshop/content/431960/{workshop_id}/
    const match = path.match(/\/workshop\/content\/\d+\/(\d+)/);
    if (match) return match[1];

    // Fallback: try to find any numeric folder name that looks like a workshop ID
    const parts = path.split("/");
    for (const part of parts) {
      if (/^\d{9,11}$/.test(part)) {
        return part;
      }
    }
    return null;
  }, []);

  // Check system status on mount
  useEffect(() => {
    const checkStatus = async () => {
      try {
        const [steam, steamcmd, authInfo] = await Promise.all([
          checkSteamInstallation(),
          checkSteamcmdInstallation(),
          getSteamAuthStatus(),
        ]);
        setSteamInstalled(steam);
        setSteamcmdInstalled(steamcmd);
        setAuthStatus(authInfo.status);
        setAuthUsername(authInfo.username ?? null);
        setHasStoredCredentials(authInfo.has_stored_credentials);
      } catch (error) {
        console.error("Failed to check installation status:", error);
      } finally {
        setStatusChecked(true);
      }
    };

    checkStatus();
  }, []);

  // Poll auth status periodically (in case user authenticates in Settings)
  useEffect(() => {
    const pollAuthStatus = async () => {
      try {
        const authInfo = await getSteamAuthStatus();
        setAuthStatus(authInfo.status);
        setAuthUsername(authInfo.username ?? null);
        setHasStoredCredentials(authInfo.has_stored_credentials);
      } catch (error) {
        console.error("Failed to poll auth status:", error);
      }
    };

    // Poll every 5 seconds
    const interval = setInterval(pollAuthStatus, 5000);
    return () => clearInterval(interval);
  }, []);

  // Fetch workshop info for a given path
  const fetchWorkshopInfo = useCallback(async (path: string): Promise<WallpaperInfo | null> => {
    const workshopId = extractWorkshopId(path);
    if (!workshopId) {
      // No workshop ID found, use folder name as fallback
      const parts = path.split("/");
      const name = parts[parts.length - 1] || "Unknown";
      return { id: path, title: name };
    }

    // Check cache first
    const cached = workshopInfoCache.current.get(workshopId);
    if (cached) return cached;

    try {
      const details = await getWorkshopDetails([workshopId]);
      if (details && details.length > 0) {
        const item = details[0];
        const info: WallpaperInfo = {
          id: workshopId,
          title: item.title,
          author: item.creator || "Unknown",
          previewUrl: item.preview_url,
        };
        workshopInfoCache.current.set(workshopId, info);
        return info;
      }
    } catch (error) {
      console.error("Failed to fetch workshop info:", error);
    }

    // Fallback to using workshop ID as title
    return { id: workshopId, title: `Wallpaper #${workshopId}` };
  }, [extractWorkshopId]);

  // Check wallpaper status periodically
  useEffect(() => {
    const checkWallpaperStatus = async () => {
      try {
        const [running, current] = await Promise.all([
          isWallpaperRunning(),
          getCurrentWallpaper(),
        ]);
        setIsPlaying(running);

        // If no wallpaper tracked by app, try detecting external process
        let activePath = current;
        if (!current) {
          const detected = await detectRunningWallpaper();
          if (detected) {
            activePath = detected;
            setIsPlaying(true);
          }
        }

        // Update path and fetch workshop info if path changed
        if (activePath && activePath !== wallpaperPath) {
          setWallpaperPath(activePath);
          const info = await fetchWorkshopInfo(activePath);
          setCurrentWallpaper(info);
        } else if (!activePath) {
          setWallpaperPath(null);
          setCurrentWallpaper(null);
        }
      } catch (error) {
        console.error("Failed to check wallpaper status:", error);
      }
    };

    // Initial check and auto-detect on start
    checkWallpaperStatus();

    // Poll every 2 seconds
    const interval = setInterval(checkWallpaperStatus, 2000);
    return () => clearInterval(interval);
  }, [wallpaperPath, fetchWorkshopInfo]);

  // Wallpaper control handlers
  const handlePlay = useCallback(async () => {
    try {
      await resumeWallpaper();
      setIsPlaying(true);
    } catch (error) {
      console.error("Failed to resume wallpaper:", error);
    }
  }, []);

  const handlePause = useCallback(async () => {
    try {
      await pauseWallpaper();
      setIsPlaying(false);
    } catch (error) {
      console.error("Failed to pause wallpaper:", error);
    }
  }, []);

  const handleStop = useCallback(async () => {
    try {
      await stopWallpaper();
      setIsPlaying(false);
      setCurrentWallpaper(null);
      setWallpaperPath(null);
    } catch (error) {
      console.error("Failed to stop wallpaper:", error);
    }
  }, []);

  const handleRandom = useCallback(() => {
    // TODO: Implement random wallpaper from library
    console.log("Random wallpaper - not yet implemented");
  }, []);

  // Keyboard shortcuts
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      // Don't trigger shortcuts when typing in inputs
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement
      ) {
        return;
      }

      // Ctrl/Cmd + K - Command palette (placeholder)
      if ((e.ctrlKey || e.metaKey) && e.key === "k") {
        e.preventDefault();
        console.log("Command palette - not yet implemented");
      }

      // Ctrl/Cmd + B - Toggle sidebar
      if ((e.ctrlKey || e.metaKey) && e.key === "b") {
        e.preventDefault();
        toggleSidebar();
      }

      // Ctrl/Cmd + 1/2/3 - View navigation
      if ((e.ctrlKey || e.metaKey) && e.key === "1") {
        e.preventDefault();
        setCurrentView("workshop");
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "2") {
        e.preventDefault();
        setCurrentView("library");
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "3") {
        e.preventDefault();
        setCurrentView("settings");
      }

      // Space - Play/Pause
      if (e.key === " " && currentWallpaper) {
        e.preventDefault();
        if (isPlaying) {
          handlePause();
        } else {
          handlePlay();
        }
      }

      // R - Random wallpaper
      if (e.key === "r" || e.key === "R") {
        e.preventDefault();
        handleRandom();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [toggleSidebar, currentWallpaper, isPlaying, handlePause, handlePlay, handleRandom]);

  // Render current view
  const renderView = () => {
    switch (currentView) {
      case "workshop":
        return <WorkshopView />;
      case "library":
        return <LibraryView />;
      case "settings":
        return <SettingsView />;
      case "dev-logs":
        return <DevLogsView />;
      default:
        return <WorkshopView />;
    }
  };

  // Loading state
  if (!statusChecked) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-background">
        <div className="flex flex-col items-center gap-4">
          <div className="size-12 animate-spin rounded-full border-4 border-border border-t-accent" />
          <p className="text-sm text-foreground-muted">Checking system status...</p>
        </div>
      </div>
    );
  }

  return (
    <>
      <AppShell
        activeView={currentView}
        onViewChange={setCurrentView}
        sidebarCollapsed={isCollapsed}
        onToggleSidebar={toggleSidebar}
        steamConnected={steamInstalled}
        steamCmdInstalled={steamcmdInstalled}
        authStatus={authStatus}
        authUsername={authUsername}
        hasStoredCredentials={hasStoredCredentials}
        currentWallpaper={currentWallpaper}
        isPlaying={isPlaying}
        onPlay={handlePlay}
        onPause={handlePause}
        onStop={handleStop}
        onRandom={handleRandom}
      >
        {/* Warning Banner */}
        {!steamcmdInstalled && (
          <div className="mx-4 mt-4 flex items-center gap-4 rounded-lg border border-warning bg-warning/10 p-4">
            <span className="text-2xl">⚠️</span>
            <div>
              <p className="font-medium text-warning">SteamCMD not found</p>
              <p className="text-sm text-foreground-muted">
                SteamCMD is required to download wallpapers. Please install it and restart the application.
              </p>
            </div>
          </div>
        )}

        {/* Main Content */}
        <div className="h-full overflow-y-auto">
          {renderView()}
        </div>
      </AppShell>

      {/* Command Palette */}
      <CommandPalette
        onNavigate={setCurrentView}
        onTogglePlay={isPlaying ? handlePause : handlePlay}
        onStop={handleStop}
        onRandom={handleRandom}
        isPlaying={isPlaying}
        hasWallpaper={!!currentWallpaper}
      />
    </>
  );
}

export default App;
