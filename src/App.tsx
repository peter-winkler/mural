import { useState, useEffect, useCallback, useRef } from "react";
import { AppShell, type View, type WallpaperInfo, CommandPalette } from "@/components/layout";
import { Toaster } from "@/components/ui/sonner";
import { toast } from "sonner";
import { keepIfSame } from "@/lib/utils";
import { useSidebar } from "@/hooks/use-sidebar";
import { useGtkTheme } from "@/hooks/useGtkTheme";
import { usePageVisible } from "@/hooks/usePageVisible";
import {
  isWallpaperRunning,
  getCurrentWallpaper,
  describeWallpaper,
  detectRunningWallpaper,
  pauseWallpaper,
  resumeWallpaper,
  stopWallpaper,
  startWallpaper,
  getWorkshopDetails,
  getSteamStatus,
  getLibraryWallpaperByWorkshopId,
  toggleFavorite,
  listLibrary,
  getWallpaperPath,
  initPreviewServerPort,
  type SteamStatus,
} from "./types/tauri";

// Views
import { WorkshopView } from "@/components/workshop";
import { StoreView } from "@/components/workshop/store-view";
import { LibraryView } from "@/components/library";
import { CreatorView } from "@/components/creator";
import { SettingsView } from "@/components/settings";
import { DevLogsView } from "@/components/dev-logs";

function App() {
  // View state
  const [currentView, setCurrentView] = useState<View>("library");
  const [discoverSource, setDiscoverSource] = useState<"steam" | "store">("steam");
  const [studioOpenPath, setStudioOpenPath] = useState<string | null>(null);

  // System status
  const [statusChecked, setStatusChecked] = useState(false);

  // Auth status
  const [steam, setSteam] = useState<SteamStatus | null>(null);

  // Sidebar state
  const { isCollapsed, toggle: toggleSidebar } = useSidebar();

  // Load GTK theme colors
  useGtkTheme();

  // Status polls pause while the window is hidden
  const pageVisible = usePageVisible();

  // Wallpaper state
  const [isPlaying, setIsPlaying] = useState(false);
  const [currentWallpaper, setCurrentWallpaper] = useState<WallpaperInfo | null>(null);
  const wallpaperPathRef = useRef<string | null>(null);
  const [isFavorite, setIsFavorite] = useState(false);
  const [libraryWallpaperId, setLibraryWallpaperId] = useState<number | null>(null);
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
    initPreviewServerPort().catch(() => {});
  }, []);

  // Steam account for the header badge; Settings may sign in or out.
  useEffect(() => {
    if (!pageVisible) return;
    const poll = async () => {
      try {
        setSteam(keepIfSame(await getSteamStatus()));
      } catch (error) {
        console.error("Failed to read Steam status:", error);
      } finally {
        setStatusChecked(true);
      }
    };
    poll();
    const interval = setInterval(poll, 5000);
    return () => clearInterval(interval);
  }, [pageVisible]);

  // Check library for favorite status
  const checkLibraryFavorite = useCallback(async (workshopId: string) => {
    try {
      const libraryEntry = await getLibraryWallpaperByWorkshopId(workshopId);
      if (libraryEntry) {
        setLibraryWallpaperId(libraryEntry.id);
        setIsFavorite(libraryEntry.is_favorite);
      } else {
        setLibraryWallpaperId(null);
        setIsFavorite(false);
      }
    } catch (error) {
      console.error("Failed to check library favorite:", error);
      setLibraryWallpaperId(null);
      setIsFavorite(false);
    }
  }, []);

  // Fetch workshop info for a given path
  // Fetch workshop info for a given path, with the engine drawing it. A
  // converted wallpaper's directory names the Workshop item it came from.
  const fetchWorkshopInfo = useCallback(async (path: string): Promise<WallpaperInfo | null> => {
    const desc = await describeWallpaper(path).catch(() => null);
    const engine = desc?.engine;
    const info = await fetchWorkshopInfoFor(path, desc?.workshop_id ?? null, desc?.title ?? null);
    return info && { ...info, engine };
  }, []);

  const fetchWorkshopInfoFor = useCallback(async (
    path: string,
    describedId: string | null,
    manifestTitle: string | null,
  ): Promise<WallpaperInfo | null> => {
    const workshopId = describedId ?? extractWorkshopId(path);
    if (!workshopId) {
      // No workshop ID: a Mural wallpaper's own title, else its folder name
      const parts = path.split("/");
      const name = manifestTitle || parts[parts.length - 1] || "Unknown";
      setLibraryWallpaperId(null);
      setIsFavorite(false);
      return { id: path, title: name };
    }

    // Check library favorite status
    checkLibraryFavorite(workshopId);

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
  }, [extractWorkshopId, checkLibraryFavorite]);

  // Check wallpaper status periodically
  useEffect(() => {
    if (!pageVisible) return;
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
        if (activePath && activePath !== wallpaperPathRef.current) {
          wallpaperPathRef.current = activePath;
          const info = await fetchWorkshopInfo(activePath);
          setCurrentWallpaper(info);
        } else if (!activePath) {
          wallpaperPathRef.current = null;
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
  }, [fetchWorkshopInfo, pageVisible]);

  // Wallpaper control handlers
  const handlePlay = useCallback(async () => {
    try {
      await resumeWallpaper();
      setIsPlaying(true);
    } catch (error) {
      console.error("Failed to resume wallpaper:", error);
      toast.error(`Failed to resume wallpaper: ${error}`);
    }
  }, []);

  const handlePause = useCallback(async () => {
    try {
      await pauseWallpaper();
      setIsPlaying(false);
    } catch (error) {
      console.error("Failed to pause wallpaper:", error);
      toast.error(`Failed to pause wallpaper: ${error}`);
    }
  }, []);

  const handleStop = useCallback(async () => {
    try {
      await stopWallpaper();
      setIsPlaying(false);
      setCurrentWallpaper(null);
      wallpaperPathRef.current = null;
    } catch (error) {
      console.error("Failed to stop wallpaper:", error);
      toast.error(`Failed to stop wallpaper: ${error}`);
    }
  }, []);

  const handleRandom = useCallback(async () => {
    try {
      // Fetch all wallpapers from library
      const wallpapers = await listLibrary({});
      if (wallpapers.length === 0) {
        console.log("No wallpapers in library");
        return;
      }

      // Filter out current wallpaper if possible
      const currentId = currentWallpaper?.id;
      const candidates = wallpapers.length > 1
        ? wallpapers.filter(w => w.workshop_id !== currentId)
        : wallpapers;
      if (candidates.length === 0) {
        toast.info("No other wallpapers are available");
        return;
      }

      // Pick a random wallpaper
      const randomIndex = Math.floor(Math.random() * candidates.length);
      const selected = candidates[randomIndex];

      // Get the wallpaper path from the workshop ID
      const wallpaperPath = await getWallpaperPath(selected.workshop_id);

      // Start the wallpaper
      await startWallpaper(wallpaperPath);
      console.log(`Started random wallpaper: ${selected.title}`);
    } catch (error) {
      console.error("Failed to start random wallpaper:", error);
      toast.error(`Failed to start random wallpaper: ${error}`);
    }
  }, [currentWallpaper?.id]);

  const handleToggleFavorite = useCallback(async () => {
    if (!libraryWallpaperId) {
      console.log("Wallpaper not in library - cannot toggle favorite");
      return;
    }
    try {
      const newFavoriteStatus = await toggleFavorite(libraryWallpaperId);
      setIsFavorite(newFavoriteStatus);
    } catch (error) {
      console.error("Failed to toggle favorite:", error);
    }
  }, [libraryWallpaperId]);

  // Stable view callbacks, so the memoised views skip re-rendering on status polls
  const openStudio = useCallback((path?: string) => {
    setStudioOpenPath(path ?? null);
    setCurrentView("studio");
  }, []);
  const clearStudioOpenPath = useCallback(() => setStudioOpenPath(null), []);
  const playCreatorWallpaper = useCallback(async (path: string) => {
    try {
      await startWallpaper(path);
    } catch (err) {
      console.error("Failed to start creator wallpaper:", err);
    }
  }, []);
  const openDevLogs = useCallback(() => setCurrentView("dev-logs"), []);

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

      // Ctrl/Cmd + B - Toggle sidebar
      if ((e.ctrlKey || e.metaKey) && e.key === "b") {
        e.preventDefault();
        toggleSidebar();
      }

      // Ctrl/Cmd + 1-4 - View navigation, in sidebar order
      const shortcutViews: Record<string, View> = {
        "1": "library",
        "2": "discover",
        "3": "studio",
        "4": "settings",
      };
      if ((e.ctrlKey || e.metaKey) && shortcutViews[e.key]) {
        e.preventDefault();
        setCurrentView(shortcutViews[e.key]);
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

  // All views are rendered simultaneously and toggled via display
  // to preserve state (scroll position, filters, etc.) across navigation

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
        steam={steam}
        currentWallpaper={currentWallpaper}
        isPlaying={isPlaying}
        isFavorite={libraryWallpaperId !== null ? isFavorite : undefined}
        onPlay={handlePlay}
        onPause={handlePause}
        onStop={handleStop}
        onRandom={handleRandom}
        onToggleFavorite={libraryWallpaperId !== null ? handleToggleFavorite : undefined}
      >
        {/* Main Content - all views stay mounted to preserve state */}
        <div style={{ display: currentView === "discover" ? "contents" : "none" }}>
          <div className="flex h-full flex-col">
            {/* Sources to find wallpapers in. The Mural Store used to be a
                Library tab; it is a place to browse, so it lives here. */}
            <div className="flex shrink-0 gap-1 border-b border-border bg-surface px-4 pt-2">
              {([
                ["steam", "Steam Workshop"],
                ["store", "Mural Store"],
              ] as const).map(([id, label]) => (
                <button
                  key={id}
                  onClick={() => setDiscoverSource(id)}
                  className={
                    "border-b-2 px-4 py-2 text-sm transition-colors " +
                    (discoverSource === id
                      ? "border-accent text-accent"
                      : "border-transparent text-foreground-muted hover:text-foreground")
                  }
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto" style={{ display: discoverSource === "steam" ? "block" : "none" }}>
              <WorkshopView />
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto" style={{ display: discoverSource === "store" ? "block" : "none" }}>
              <StoreView isActive={currentView === "discover" && discoverSource === "store"} />
            </div>
          </div>
        </div>
        <div style={{ display: currentView === "library" ? "contents" : "none" }}>
          <div className="h-full overflow-y-auto">
            <LibraryView
              isActive={currentView === "library"}
              onOpenStudio={openStudio}
            />
          </div>
        </div>
        <div style={{ display: currentView === "studio" ? "contents" : "none" }}>
          <div className="h-full overflow-hidden">
            <CreatorView
              isActive={currentView === "studio"}
              openPath={studioOpenPath}
              onOpened={clearStudioOpenPath}
              onPlayWallpaper={playCreatorWallpaper}
            />
          </div>
        </div>
        <div style={{ display: currentView === "settings" ? "contents" : "none" }}>
          <div className="h-full overflow-y-auto">
            <SettingsView
              isActive={currentView === "settings"}
              onOpenDevLogs={openDevLogs}
            />
          </div>
        </div>
        <div style={{ display: currentView === "dev-logs" ? "contents" : "none" }}>
          <div className="h-full overflow-y-auto">
            <DevLogsView isActive={currentView === "dev-logs"} />
          </div>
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

      {/* Toast notifications */}
      <Toaster />
    </>
  );
}

export default App;
