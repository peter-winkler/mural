import { useState, useEffect, useCallback, useRef } from "react";
import { LibraryToolbar } from "./library-toolbar";
import { CollectionTabs } from "./collection-tabs";
import {
  WallpaperGrid,
  WallpaperDetail,
  playsNative,
  type EngineChoice,
  type WallpaperActionHandlers,
  type WallpaperData,
  type Collection as WallpaperCollection,
} from "@/components/wallpaper";
import { ServiceInstallDialog, isServicePromptDismissed } from "@/components/dialogs";
import { AlertCircle, Download } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  listLibrary,
  getLibraryStats,
  listCollections,
  createCollection,
  listDownloadedWallpapers,
  getWorkshopDetails,
  addToLibrary,
  getWallpaperPath,
  toggleFavorite,
  deleteFromLibrary,
  addToCollection,
  startWallpaper,
  startPreview,
  refreshLibraryAuthorNames,
  unsubscribeFromWorkshop,
  getWallpaperWarnings,
  getServiceStatus,
  listCreatorWallpapers,
  getPathMarks,
  togglePathFavorite,
  addPathToCollection,
  deleteCreatorWallpaper,
  convertWorkshopWallpaper,
  refreshLibraryPreviews,
  setPreferredEngine,
  remixWallpaper,
  type Wallpaper,
  type Collection,
  type LibraryStats,
  type WallpaperFilter,
  type NewWallpaper,
  type LibrarySortBy,
  type CreatorWallpaper,
  type PathMarks,
} from "@/types/tauri";
import { toast } from "sonner";
import { publishProject } from "@/lib/publish";

function libraryWallpaperToWallpaperData(
  wallpaper: Wallpaper
): WallpaperData {
  return {
    id: String(wallpaper.id),
    workshopId: wallpaper.workshop_id,
    title: wallpaper.title,
    author: wallpaper.author || "Unknown",
    previewUrl: wallpaper.preview_path,
    isDownloaded: true,
    isFavorite: wallpaper.is_favorite,
    origin: wallpaper.source === "mural_store" ? "store" : "steam",
    nativePath: wallpaper.native_path,
    preferOriginal: wallpaper.preferred_engine === "wallpaper_engine",
    preferNative: wallpaper.preferred_engine === "native",
    nativeFidelity: wallpaper.native_fidelity,
  };
}

/** Card id for a wallpaper made in Studio (not a library DB row). */
const CREATED_PREFIX = "created:";

function creatorWallpaperToWallpaperData(w: CreatorWallpaper, marks?: PathMarks): WallpaperData {
  return {
    id: CREATED_PREFIX + w.path,
    title: w.manifest.title || w.path.split("/").pop() || "Untitled",
    author: "You",
    previewUrl: w.manifest.preview ? `${w.path}/${w.manifest.preview}` : undefined,
    isDownloaded: true,
    isFavorite: !!marks?.favorites.includes(w.path),
    type: w.manifest.type,
    origin: "mine",
    nativePath: w.path,
  };
}

export type OriginFilter = "all" | "steam" | "mine" | "store";
export type EngineFilter = "any" | "native" | "we";

interface MergeOptions {
  query: string;
  favoritesOnly: boolean;
  collection: number | null;
  sortBy: LibrarySortBy;
  origin?: OriginFilter;
  engine?: EngineFilter;
  marks?: PathMarks;
}

/**
 * One card per wallpaper. Library rows are already filtered and sorted by the
 * backend; wallpapers made in Studio join them unless they are a Workshop
 * item's conversion (shown as that item's card) or a filter they cannot match
 * (favourites, collections) is on.
 */
export function mergeLibrary(
  rows: Wallpaper[],
  created: CreatorWallpaper[],
  opts: MergeOptions,
): WallpaperData[] {
  const keep = (w: WallpaperData) =>
    (!opts.origin || opts.origin === "all" || w.origin === opts.origin) &&
    (!opts.engine || opts.engine === "any" || (opts.engine === "native") === playsNative(w));
  const steam = rows.map(libraryWallpaperToWallpaperData).filter(keep);
  const q = opts.query.trim().toLowerCase();
  const inCollection = (path: string) =>
    !!opts.marks?.collections.some(([c, p]) => c === opts.collection && p === path);
  const own = created
    .filter((w) => !w.manifest.source?.workshop_id)
    .filter((w) => !opts.collection || inCollection(w.path))
    .map((w) => creatorWallpaperToWallpaperData(w, opts.marks))
    .filter((w) => !opts.favoritesOnly || w.isFavorite)
    .filter((w) => !q || w.title.toLowerCase().includes(q))
    .filter(keep);
  if (opts.sortBy === "title") {
    return [...own, ...steam].sort((x, y) => x.title.localeCompare(y.title));
  }
  return [...own, ...steam];
}

const ORIGIN_CHIPS: [OriginFilter, string][] = [
  ["all", "All"],
  ["steam", "From Steam"],
  ["mine", "Made by me"],
  ["store", "From Store"],
];
const ENGINE_CHIPS: [EngineFilter, string][] = [
  ["any", "Any engine"],
  ["native", "◆ Native"],
  ["we", "◇ Needs Wallpaper Engine"],
];

function FilterChips<T extends string>({ chips, value, onChange }: {
  chips: [T, string][];
  value: T;
  onChange: (v: T) => void;
}) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {chips.map(([id, label]) => (
        <button
          key={id}
          onClick={() => onChange(id)}
          className={
            "rounded-full border px-3 py-1 text-xs transition-colors " +
            (value === id
              ? "border-accent bg-accent text-accent-foreground"
              : "border-border text-foreground-muted hover:text-foreground")
          }
        >
          {label}
        </button>
      ))}
    </div>
  );
}

interface LibraryViewProps {
  isActive?: boolean;
  /** Switch to Studio, opening the given project if there is one. */
  onOpenStudio?: (path?: string) => void;
}

/**
 * Everything you have, one card per wallpaper: Workshop items from the
 * library database, and wallpapers made in Studio. A converted Workshop
 * wallpaper is not a card of its own; it is its Steam card's native version
 * (`native_path`), which Apply plays.
 */
export function LibraryView({ isActive = true, onOpenStudio }: LibraryViewProps) {
  // Filter state
  const [searchQuery, setSearchQuery] = useState("");
  const [showFavoritesOnly, setShowFavoritesOnly] = useState(false);
  const [selectedCollection, setSelectedCollection] = useState<number | null>(null);
  const [sortBy, setSortBy] = useState<LibrarySortBy>("recently_added");
  const [originFilter, setOriginFilter] = useState<OriginFilter>("all");
  const [engineFilter, setEngineFilter] = useState<EngineFilter>("any");

  // Data state
  const [wallpapers, setWallpapers] = useState<Wallpaper[]>([]);
  const [collections, setCollections] = useState<Collection[]>([]);
  const [stats, setStats] = useState<LibraryStats | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string>("");
  const [creatorWallpapers, setCreatorWallpapers] = useState<CreatorWallpaper[]>([]);
  const [pathMarks, setPathMarks] = useState<PathMarks>({ favorites: [], collections: [] });
  const [creatorLoading, setCreatorLoading] = useState(false);

  // Sync state
  const [syncing, setSyncing] = useState(false);
  const [syncStatus, setSyncStatus] = useState("");

  // Detail modal state
  const [selectedWallpaper, setSelectedWallpaper] = useState<WallpaperData | null>(null);
  const [detailOpen, setDetailOpen] = useState(false);

  // Service install dialog state
  const [serviceDialogOpen, setServiceDialogOpen] = useState(false);
  const pendingApplyRef = useRef<{ wallpaper: WallpaperData; path: string } | null>(null);

  // Load library data
  const loadLibrary = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const filter: WallpaperFilter = {
        query: searchQuery || undefined,
        favorite_only: showFavoritesOnly,
        collection_id: selectedCollection || undefined,
        sort_by: sortBy,
      };
      const items = await listLibrary(filter);
      setWallpapers(items);
    } catch (err) {
      console.error("Failed to load library:", err);
      setError(`Failed to load library: ${err}`);
    } finally {
      setLoading(false);
    }
  }, [searchQuery, showFavoritesOnly, selectedCollection, sortBy]);

  const loadCollections = async () => {
    try {
      const cols = await listCollections();
      setCollections(cols);
    } catch (err) {
      console.error("Failed to load collections:", err);
    }
  };

  const loadStats = async () => {
    try {
      const libraryStats = await getLibraryStats();
      setStats(libraryStats);
    } catch (err) {
      console.error("Failed to load stats:", err);
    }
  };

  // Initial load
  useEffect(() => {
    const initialize = async () => {
      // Refresh author names on first load to fix any Steam IDs
      try {
        const updatedCount = await refreshLibraryAuthorNames();
        if (updatedCount > 0) {
          console.log(`Updated ${updatedCount} author names on initial load`);
        }
      } catch (err) {
        console.error("Failed to refresh author names on load:", err);
      }

      // Load library data
      loadLibrary();
      loadCollections();
      loadStats();

      // Refresh any CDN preview URLs to local cached files (fire-and-forget)
      refreshLibraryPreviews()
        .then((count) => {
          if (count > 0) {
            loadLibrary();
          }
        })
        .catch((err) => console.warn("Preview refresh failed:", err));
    };

    initialize();
  }, []);

  // Reload when filters change
  useEffect(() => {
    loadLibrary();
  }, [loadLibrary]);

  // Reload when view becomes active (e.g., after unsubscribing from workshop)
  useEffect(() => {
    if (isActive) {
      loadLibrary();
      loadStats();
    }
  }, [isActive]);

  // Wallpapers made in Studio (and conversions, which are matched to their
  // Steam card below). Reloaded whenever the Library is shown.
  const loadCreated = useCallback(() => {
    setCreatorLoading(true);
    getPathMarks()
      .then(setPathMarks)
      .catch((err) => console.error("Failed to load project favourites:", err));
    listCreatorWallpapers()
      .then(setCreatorWallpapers)
      .catch((err) => console.error("Failed to load creator wallpapers:", err))
      .finally(() => setCreatorLoading(false));
  }, []);
  useEffect(() => {
    if (isActive) loadCreated();
  }, [isActive, loadCreated]);

  // Handle sync subscriptions
  const handleSync = async () => {
    setSyncing(true);
    setSyncStatus("Scanning Steam Workshop directory...");

    try {
      const workshopIds = await listDownloadedWallpapers();
      setSyncStatus(`Found ${workshopIds.length} subscribed wallpapers...`);

      if (workshopIds.length === 0) {
        setSyncStatus("No subscribed wallpapers found in Steam Workshop directory.");
        toast.info("No subscribed wallpapers found");
        setTimeout(() => setSyncStatus(""), 3000);
        return;
      }

      // Get current library to check for existing wallpapers
      const currentLibrary = await listLibrary({});
      const existingWorkshopIds = new Set(currentLibrary.map((w) => w.workshop_id));

      // Filter out wallpapers that are already in the library
      const newWorkshopIds = workshopIds.filter((id) => !existingWorkshopIds.has(id));

      if (newWorkshopIds.length === 0) {
        setSyncStatus(`All ${workshopIds.length} wallpapers are already in your library!`);
        toast.success("Library is up to date");
        setTimeout(() => setSyncStatus(""), 3000);
        return;
      }

      setSyncStatus(`Found ${newWorkshopIds.length} new wallpapers...`);

      // Fetch details for new workshop items
      const details = await getWorkshopDetails(newWorkshopIds);
      setSyncStatus(`Adding ${details.length} wallpapers to library...`);

      // Add each to library
      let added = 0;
      for (const item of details) {
        let filePath = "";
        try {
          filePath = await getWallpaperPath(item.publishedfileid);
        } catch {
          console.warn(`Could not get path for ${item.publishedfileid}`);
        }

        const newWallpaper: NewWallpaper = {
          workshop_id: item.publishedfileid,
          title: item.title,
          description: item.description || "",
          author: item.creator,
          file_path: filePath,
          preview_path: item.preview_url,
          tags: item.tags?.map((t) => t.tag) || [],
        };

        try {
          await addToLibrary(newWallpaper);
          added++;
        } catch (err) {
          console.error(`Failed to add ${item.title}:`, err);
        }
      }

      setSyncStatus(`Added ${added} wallpapers!`);
      toast.success(`Added ${added} new wallpapers to library`);

      // Refresh author names for all library items (fixes Steam IDs → display names)
      setSyncStatus("Refreshing author names...");
      try {
        const updatedCount = await refreshLibraryAuthorNames();
        console.log(`Updated ${updatedCount} author names`);
      } catch (err) {
        console.error("Failed to refresh author names:", err);
      }

      await loadLibrary();
      await loadStats();

      setTimeout(() => setSyncStatus(""), 3000);
    } catch (err) {
      console.error("Sync failed:", err);
      setSyncStatus(`Sync failed: ${err}`);
      toast.error(`Sync failed: ${err}`);
      setTimeout(() => setSyncStatus(""), 5000);
    } finally {
      setSyncing(false);
    }
  };

  // Handle create collection
  const handleCreateCollection = async (name: string) => {
    try {
      await createCollection(name);
      await loadCollections();
      await loadStats();
      toast.success(`Created collection "${name}"`);
    } catch (err) {
      console.error("Failed to create collection:", err);
      toast.error(`Failed to create collection: ${err}`);
    }
  };

  // Client-side pagination
  const PAGE_SIZE = 48;
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);

  // Reset pagination when wallpapers list changes (filter/sort change)
  useEffect(() => {
    setVisibleCount(PAGE_SIZE);
  }, [wallpapers, creatorWallpapers, originFilter, engineFilter]);

  const allWallpaperData: WallpaperData[] = mergeLibrary(
    wallpapers,
    creatorWallpapers,
    {
      query: searchQuery,
      favoritesOnly: showFavoritesOnly,
      collection: selectedCollection,
      sortBy,
      origin: originFilter,
      engine: engineFilter,
      marks: pathMarks,
    },
  );
  const wallpaperData = allWallpaperData.slice(0, visibleCount);

  // Keep the open detail view in step with reloads (a conversion, an engine
  // choice), so it shows the wallpaper as it is now.
  useEffect(() => {
    setSelectedWallpaper((w) => (w && allWallpaperData.find((x) => x.id === w.id)) ?? w);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wallpapers, creatorWallpapers]);
  const hasMore = visibleCount < allWallpaperData.length;
  const handleLoadMore = () => setVisibleCount((n) => n + PAGE_SIZE);

  // Convert collections for WallpaperCard
  const wallpaperCollections: WallpaperCollection[] = collections.map((c) => ({
    id: c.id,
    name: c.name,
  }));

  // Show compatibility warnings from lwe after a short delay for warnings to accumulate.
  const showCompatibilityWarnings = () => {
    setTimeout(async () => {
      try {
        const warnings = await getWallpaperWarnings();
        if (warnings.length === 0) return;
        const uniqueWarnings = [...new Map(warnings.map(w => [w.message, w])).values()];
        const warningMessages = uniqueWarnings.slice(0, 3).map(w => w.message);
        const moreCount = uniqueWarnings.length - 3;
        toast.warning(
          <div className="space-y-1">
            <div className="font-medium">Compatibility Issues</div>
            <div className="text-sm opacity-90">
              {warningMessages.map((msg, i) => (
                <div key={i}>• {msg}</div>
              ))}
              {moreCount > 0 && <div>• ...and {moreCount} more</div>}
            </div>
          </div>,
          { duration: 8000 }
        );
      } catch {
        // Non-critical — swallow silently
      }
    }, 2000);
  };

  // Actually apply the wallpaper (called after service check)
  const doApplyWallpaper = async (wallpaper: WallpaperData, path: string) => {
    try {
      await startWallpaper(path);
      toast.success(`Applied "${wallpaper.title}"`);
      showCompatibilityWarnings();
    } catch (err) {
      console.error("Failed to apply wallpaper:", err);
      toast.error(`Failed to apply: ${err}`);
    }
  };

  // Handle apply wallpaper (with service check)
  /** The directory to play: the native version when there is one, else
   * the Workshop original (or, with `original`, always the original). */
  const resolvePlayPath = async (wallpaper: WallpaperData, original = false): Promise<string | null> => {
    if (wallpaper.id.startsWith(CREATED_PREFIX)) return wallpaper.id.slice(CREATED_PREFIX.length);
    if (!original && playsNative(wallpaper)) return wallpaper.nativePath!;
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return null;
    let path = libraryWallpaper.file_path;
    if (!path && libraryWallpaper.workshop_id) {
      path = await getWallpaperPath(libraryWallpaper.workshop_id);
    }
    return path || null;
  };

  const handleApply = (wallpaper: WallpaperData) => applyWith(wallpaper, false);

  const applyWith = async (wallpaper: WallpaperData, original: boolean) => {
    try {
      const path = await resolvePlayPath(wallpaper, original);

      if (!path) {
        toast.error("Wallpaper path not found");
        return;
      }

      // Check if we should show the service install prompt
      const serviceStatus = await getServiceStatus();
      if (!serviceStatus.installed && !isServicePromptDismissed()) {
        // Store pending apply and show dialog
        pendingApplyRef.current = { wallpaper, path };
        setServiceDialogOpen(true);
        return;
      }

      // Apply directly if service is installed or prompt was dismissed
      await doApplyWallpaper(wallpaper, path);
    } catch (err) {
      console.error("Failed to apply wallpaper:", err);
      toast.error(`Failed to apply: ${err}`);
    }
  };

  // Handle service dialog completion
  const handleServiceDialogComplete = () => {
    if (pendingApplyRef.current) {
      const { wallpaper, path } = pendingApplyRef.current;
      pendingApplyRef.current = null;
      doApplyWallpaper(wallpaper, path);
    }
  };

  // Handle view details
  const handleViewDetails = (wallpaper: WallpaperData) => {
    setSelectedWallpaper(wallpaper);
    setDetailOpen(true);
  };

  // Handle preview (windowed mode)
  const handlePreview = async (wallpaper: WallpaperData) => {
    try {
      const path = await resolvePlayPath(wallpaper);

      if (!path) {
        toast.error("Wallpaper path not found");
        return;
      }

      await startPreview(path);
      toast.success(`Previewing "${wallpaper.title}"`);
      showCompatibilityWarnings();
    } catch (err) {
      console.error("Failed to preview wallpaper:", err);
      toast.error(`Failed to preview: ${err}`);
    }
  };

  // Handle toggle favorite (optimistic update)
  const handleToggleFavorite = (wallpaper: WallpaperData) => {
    if (wallpaper.id.startsWith(CREATED_PREFIX)) {
      const path = wallpaper.id.slice(CREATED_PREFIX.length);
      togglePathFavorite(path)
        .then((on) => {
          setPathMarks((m) => ({
            ...m,
            favorites: on ? [...m.favorites, path] : m.favorites.filter((p) => p !== path),
          }));
          toast.success(on ? "Added to favorites" : "Removed from favorites");
          loadStats();
        })
        .catch((err) => toast.error(`Failed to update favorite: ${err}`));
      return;
    }
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    const libraryId = libraryWallpaper.id;
    const currentState = libraryWallpaper.is_favorite;
    const newState = !currentState;

    // Optimistically update UI immediately
    setWallpapers((prev) =>
      prev.map((w) =>
        w.id === libraryId ? { ...w, is_favorite: newState } : w
      )
    );

    // Fire off the API call without blocking
    toggleFavorite(libraryId)
      .then((serverState) => {
        // Server might return different state, sync if needed
        if (serverState !== newState) {
          setWallpapers((prev) =>
            prev.map((w) =>
              w.id === libraryId ? { ...w, is_favorite: serverState } : w
            )
          );
        }
        toast.success(serverState ? "Added to favorites" : "Removed from favorites");
        loadStats();
      })
      .catch((err) => {
        console.error("Failed to toggle favorite:", err);
        toast.error(`Failed to update favorite: ${err}`);
        // Revert the optimistic update on failure
        setWallpapers((prev) =>
          prev.map((w) =>
            w.id === libraryId ? { ...w, is_favorite: currentState } : w
          )
        );
      });
  };

  // Handle add to collection
  const handleAddToCollection = async (wallpaper: WallpaperData, collectionId: number) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    const path = wallpaper.id.startsWith(CREATED_PREFIX)
      ? wallpaper.id.slice(CREATED_PREFIX.length)
      : null;
    if (!libraryWallpaper && !path) return;

    try {
      if (path) {
        await addPathToCollection(collectionId, path);
        setPathMarks((m) => ({ ...m, collections: [...m.collections, [collectionId, path]] }));
      } else {
        await addToCollection(collectionId, libraryWallpaper!.id);
      }
      const collection = collections.find((c) => c.id === collectionId);
      toast.success(`Added to "${collection?.name}"`);
    } catch (err) {
      console.error("Failed to add to collection:", err);
      toast.error(`Failed to add to collection: ${err}`);
    }
  };

  // Handle open in workshop
  const handleOpenInWorkshop = (wallpaper: WallpaperData) => {
    if (wallpaper.workshopId) {
      window.open(
        `https://steamcommunity.com/sharedfiles/filedetails/?id=${wallpaper.workshopId}`,
        "_blank"
      );
    }
  };

  // Handle unsubscribe from Steam Workshop (also deletes from library) - optimistic update
  const handleUnsubscribe = (wallpaper: WallpaperData) => {
    if (!wallpaper.workshopId) return;

    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    const workshopId = wallpaper.workshopId;
    const libraryId = libraryWallpaper.id;
    const title = wallpaper.title;

    // Optimistically remove from UI immediately
    setWallpapers((prev) => prev.filter((w) => w.id !== libraryId));

    // Fire off the API calls without blocking
    Promise.all([
      unsubscribeFromWorkshop(workshopId),
      deleteFromLibrary(libraryId),
    ])
      .then(() => {
        toast.success(`Unsubscribed and removed "${title}"`);
        // Refresh stats in background
        loadStats();
      })
      .catch((err) => {
        console.error("Failed to unsubscribe:", err);
        toast.error(`Failed to unsubscribe: ${err}`);
        // Revert the optimistic update on failure
        loadLibrary();
      });
  };

  // Choose which engine plays a converted Workshop wallpaper (remembered)
  const handleSetEngine = async (wallpaper: WallpaperData, engine: EngineChoice) => {
    const row = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!row) return;
    const preferred = engine === "automatic" ? null : engine;
    try {
      await setPreferredEngine(row.id, preferred);
      setWallpapers((prev) =>
        prev.map((w) => (w.id === row.id ? { ...w, preferred_engine: preferred } : w)),
      );
      setSelectedWallpaper((w) =>
        w && w.id === wallpaper.id
          ? { ...w, preferOriginal: engine === "wallpaper_engine", preferNative: engine === "native" }
          : w,
      );
      toast.success(
        engine === "native"
          ? `"${wallpaper.title}" plays natively`
          : engine === "wallpaper_engine"
            ? `"${wallpaper.title}" plays the Wallpaper Engine original`
            : `"${wallpaper.title}" picks its engine automatically`,
      );
    } catch (err) {
      toast.error(`Failed to save engine choice: ${err}`);
    }
  };

  // Copy a converted wallpaper into a Studio project of its own, and open Studio
  const handleRemix = async (wallpaper: WallpaperData) => {
    if (!wallpaper.nativePath) return;
    try {
      const project = await remixWallpaper(wallpaper.nativePath);
      toast.success(`Remixed into Studio as "${project.manifest.title}"`);
      setDetailOpen(false);
      onOpenStudio?.(project.path);
    } catch (err) {
      toast.error(`Remix failed: ${err}`);
    }
  };

  const createdPath = (w: WallpaperData) =>
    w.id.startsWith(CREATED_PREFIX) ? w.id.slice(CREATED_PREFIX.length) : null;

  const handleEditInStudio = (wallpaper: WallpaperData) => {
    const path = createdPath(wallpaper);
    if (!path) return;
    setDetailOpen(false);
    onOpenStudio?.(path);
  };

  const handlePublish = async (wallpaper: WallpaperData) => {
    const project = creatorWallpapers.find((w) => w.path === createdPath(wallpaper));
    if (!project) return;
    await publishProject(project);
    loadCreated();
  };

  // Remove: your own project is deleted, anything else leaves the Library
  const handleRemove = (wallpaper: WallpaperData) => {
    setDetailOpen(false);
    if (createdPath(wallpaper)) void handleDeleteCreated(wallpaper);
    else handleUnsubscribe(wallpaper);
  };

  const actionHandlers: WallpaperActionHandlers = {
    onApply: handleApply,
    onPreview: handlePreview,
    onViewDetails: handleViewDetails,
    onSetEngine: handleSetEngine,
    onConvert: (w) => void handleConvertToMural(w),
    onRemix: handleRemix,
    onEditInStudio: handleEditInStudio,
    onToggleFavorite: handleToggleFavorite,
    onAddToCollection: handleAddToCollection,
    onOpenInWorkshop: handleOpenInWorkshop,
    onPublish: handlePublish,
    onRemove: handleRemove,
  };

  // Delete a wallpaper made in Studio
  const handleDeleteCreated = async (wallpaper: WallpaperData) => {
    if (!wallpaper.id.startsWith(CREATED_PREFIX)) return;
    if (!confirm(`Delete "${wallpaper.title}"?`)) return;
    const path = wallpaper.id.slice(CREATED_PREFIX.length);
    try {
      await deleteCreatorWallpaper(path);
      setCreatorWallpapers((prev) => prev.filter((x) => x.path !== path));
      toast.success(`Deleted "${wallpaper.title}"`);
    } catch (err) {
      toast.error(`Failed to delete: ${err}`);
    }
  };

  // Handle converting a WE wallpaper to Mural native format
  const handleConvertToMural = async (wallpaper: WallpaperData) => {
    const libraryWallpaper = wallpapers.find((w) => String(w.id) === wallpaper.id);
    if (!libraryWallpaper) return;

    let path = libraryWallpaper.file_path;
    if (!path && libraryWallpaper.workshop_id) {
      try {
        path = await getWallpaperPath(libraryWallpaper.workshop_id);
      } catch {
        toast.error("Could not resolve wallpaper path for conversion");
        return;
      }
    }

    if (!path) {
      toast.error("Wallpaper path not found");
      return;
    }

    const toastId = toast.loading(`Converting "${wallpaper.title}"…`);
    try {
      const result = await convertWorkshopWallpaper(path);
      toast.dismiss(toastId);

      if (result.warnings.length > 0) {
        const shown = result.warnings.slice(0, 3);
        const moreCount = result.warnings.length - 3;
        toast.success(
          <div className="space-y-1">
            <div className="font-medium">Converted "{wallpaper.title}"</div>
            <div className="text-sm opacity-90">
              {shown.map((msg, i) => (
                <div key={i}>⚠ {msg}</div>
              ))}
              {moreCount > 0 && <div>…and {moreCount} more warning{moreCount !== 1 ? "s" : ""}</div>}
            </div>
          </div>,
          { duration: 8000 }
        );
      } else {
        toast.success(`Converted "${wallpaper.title}"; Apply now plays it natively`);
      }
      await loadLibrary();
      loadCreated();
    } catch (err) {
      toast.dismiss(toastId);
      toast.error(`Conversion failed: ${err}`);
    }
  };

  return (
    <div className="flex flex-col h-full">
      {/* Toolbar */}
      <div className="shrink-0 p-4 border-b border-border space-y-3">
        <LibraryToolbar
          searchQuery={searchQuery}
          onSearchChange={setSearchQuery}
          showFavoritesOnly={showFavoritesOnly}
          onToggleFavorites={() => setShowFavoritesOnly(!showFavoritesOnly)}
          sortBy={sortBy}
          onSortChange={setSortBy}
          onSync={handleSync}
          isSyncing={syncing}
          syncStatus={syncStatus}
          stats={stats}
          onCreateCollection={handleCreateCollection}
        />

        <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
          <FilterChips chips={ORIGIN_CHIPS} value={originFilter} onChange={setOriginFilter} />
          <FilterChips chips={ENGINE_CHIPS} value={engineFilter} onChange={setEngineFilter} />
        </div>

        <CollectionTabs
          collections={collections}
          selectedCollection={selectedCollection}
          onSelectCollection={setSelectedCollection}
        />
      </div>

      {/* Error Banner */}
      {error && (
        <div className="mx-4 mt-4 p-4 rounded-lg bg-error/10 border border-error/30 flex items-start gap-3">
          <AlertCircle className="size-5 text-error shrink-0 mt-0.5" />
          <p className="text-sm text-error">{error}</p>
        </div>
      )}

      {/* Grid */}
      <div className="flex-1 min-h-0 p-4">
        <WallpaperGrid
          wallpapers={wallpaperData}
          collections={wallpaperCollections}
          isLoading={loading || (creatorLoading && allWallpaperData.length === 0)}
          actions={actionHandlers}
          hasMore={hasMore}
          onLoadMore={handleLoadMore}
          emptyState={
            <div className="text-center py-12">
              <Download className="size-12 text-foreground-muted mx-auto mb-4" />
              <p className="text-lg font-medium text-foreground-secondary">
                Your library is empty
              </p>
              <p className="text-sm text-foreground-muted mt-1">
                Find wallpapers in Discover, or make one in Studio
              </p>
              <Button variant="outline" className="mt-4 gap-2" onClick={handleSync}>
                Or sync your Steam subscriptions
              </Button>
            </div>
          }
        />
      </div>

      {/* Detail Modal */}
      <WallpaperDetail
        wallpaper={selectedWallpaper}
        open={detailOpen}
        onOpenChange={setDetailOpen}
        collections={wallpaperCollections}
        actions={actionHandlers}
      />

      {/* Service Install Dialog */}
      <ServiceInstallDialog
        open={serviceDialogOpen}
        onOpenChange={setServiceDialogOpen}
        onComplete={handleServiceDialogComplete}
      />
    </div>
  );
}
