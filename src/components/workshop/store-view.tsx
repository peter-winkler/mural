/**
 * Community Store browsing UI.
 *
 * Displays wallpapers published by the community, with search/filter,
 * a wallpaper grid, and install/play actions.
 */
import { memo, useState, useEffect, useCallback } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { cn } from "@/lib/utils";
import {
  Search,
  Download,
  Play,
  RefreshCw,
  Globe,
  FileCode,
  Store,
} from "lucide-react";
import {
  type StoreWallpaper,
  type StoreListParams,
  listStoreWallpapers,
  installStoreWallpaper,
  isStoreWallpaperInstalled,
  startWallpaper,
} from "@/types/tauri";
import { toast } from "sonner";

// ── StoreCard ──────────────────────────────────────────────────────────────

interface StoreCardProps {
  wallpaper: StoreWallpaper;
  installed: boolean;
  onInstall: () => Promise<string>;
  onPlay: (path: string) => Promise<void>;
}

function StoreCard({ wallpaper, installed, onInstall, onPlay }: StoreCardProps) {
  const [busy, setBusy] = useState(false);
  const [localPath, setLocalPath] = useState<string | null>(null);

  const handleInstall = async () => {
    setBusy(true);
    try {
      const path = await onInstall();
      setLocalPath(path);
    } catch {
      // ignore — parent handles toast
    } finally {
      setBusy(false);
    }
  };

  const handlePlay = async () => {
    if (!localPath) return;
    setBusy(true);
    try {
      await onPlay(localPath);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="group flex flex-col overflow-hidden rounded-lg border border-border bg-surface transition-all hover:border-accent/40">
      {/* Preview */}
      <div className="relative aspect-video bg-background/50 overflow-hidden">
        {wallpaper.preview_url ? (
          <img
            src={wallpaper.preview_url}
            alt={wallpaper.title}
            className="h-full w-full object-cover"
            loading="lazy"
          />
        ) : (
          <div className="flex h-full items-center justify-center">
            {wallpaper.type === "shader" ? (
              <FileCode className="size-10 text-foreground-muted/20" />
            ) : (
              <Globe className="size-10 text-foreground-muted/20" />
            )}
          </div>
        )}
        <div className="absolute left-2 top-2 flex items-center gap-1 rounded-full bg-background/80 px-2 py-0.5 text-xs font-medium backdrop-blur-sm">
          {wallpaper.type === "shader" ? (
            <FileCode className="size-3 text-accent" />
          ) : (
            <Globe className="size-3 text-accent" />
          )}
          {wallpaper.type}
        </div>
      </div>

      {/* Info */}
      <div className="flex flex-1 flex-col gap-1 p-3">
        <p className="text-sm font-medium leading-tight truncate" title={wallpaper.title}>
          {wallpaper.title}
        </p>
        <p className="text-xs text-foreground-muted truncate">{wallpaper.author_name}</p>
        {wallpaper.description && (
          <p className="mt-0.5 text-xs text-foreground-muted/80 line-clamp-2">
            {wallpaper.description}
          </p>
        )}
        <div className="mt-auto flex items-center justify-between pt-2">
          <span className="text-xs text-foreground-muted">
            {wallpaper.downloads.toLocaleString()} downloads
          </span>
          {wallpaper.tags.slice(0, 2).map((tag) => (
            <span
              key={tag}
              className="rounded bg-accent/10 px-1.5 py-0.5 text-xs text-accent"
            >
              {tag}
            </span>
          ))}
        </div>
      </div>

      {/* Actions */}
      <div className="flex gap-1.5 border-t border-border p-2">
        {installed && localPath ? (
          <>
            <Button
              size="sm"
              className="flex-1 h-7 text-xs"
              onClick={handlePlay}
              disabled={busy}
            >
              <Play className="mr-1.5 size-3" />
              Apply
            </Button>
          </>
        ) : (
          <Button
            size="sm"
            variant="outline"
            className="flex-1 h-7 text-xs"
            onClick={handleInstall}
            disabled={busy}
          >
            {busy ? (
              <RefreshCw className="mr-1.5 size-3 animate-spin" />
            ) : (
              <Download className="mr-1.5 size-3" />
            )}
            {busy ? "Installing…" : "Install"}
          </Button>
        )}
      </div>
    </div>
  );
}

// ── StoreView ──────────────────────────────────────────────────────────────

interface StoreViewProps {
  isActive: boolean;
}

export const StoreView = memo(function StoreView({ isActive }: StoreViewProps) {
  const [wallpapers, setWallpapers] = useState<StoreWallpaper[]>([]);
  const [installed, setInstalled] = useState<Record<string, boolean>>({});
  const [loading, setLoading] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [typeFilter, setTypeFilter] = useState<"" | "shader" | "web">("");
  const [sort, setSort] = useState<"newest" | "popular">("newest");
  const [offset, setOffset] = useState(0);

  const LIMIT = 24;

  const loadWallpapers = useCallback(
    async (reset = false) => {
      setLoading(true);
      try {
        const params: StoreListParams = {
          q: searchQuery || undefined,
          wallpaper_type: typeFilter || undefined,
          sort,
          limit: LIMIT,
          offset: reset ? 0 : offset,
        };
        const items = await listStoreWallpapers(params);
        if (reset) {
          setWallpapers(items);
          setOffset(0);
        } else {
          setWallpapers((prev) => [...prev, ...items]);
        }

        // Check installed status for each item
        const checks: Record<string, boolean> = {};
        await Promise.all(
          items.map(async (w) => {
            try {
              checks[w.id] = await isStoreWallpaperInstalled(w.id);
            } catch {
              checks[w.id] = false;
            }
          })
        );
        setInstalled((prev) => ({ ...prev, ...checks }));
      } catch (err) {
        toast.error(`Failed to load store: ${err}`);
      } finally {
        setLoading(false);
      }
    },
    [searchQuery, typeFilter, sort, offset]
  );

  // Reload on filter change or tab activation
  useEffect(() => {
    if (isActive) loadWallpapers(true);
  }, [isActive, searchQuery, typeFilter, sort]);

  const handleInstall = async (wallpaper: StoreWallpaper): Promise<string> => {
    try {
      const path = await installStoreWallpaper(wallpaper.id);
      setInstalled((prev) => ({ ...prev, [wallpaper.id]: true }));
      toast.success(`Installed "${wallpaper.title}"`);
      return path;
    } catch (err) {
      toast.error(`Failed to install: ${err}`);
      throw err;
    }
  };

  const handlePlay = async (path: string) => {
    try {
      await startWallpaper(path);
      toast.success("Wallpaper applied");
    } catch (err) {
      toast.error(`Failed to apply: ${err}`);
    }
  };

  const loadMore = () => {
    const newOffset = offset + LIMIT;
    setOffset(newOffset);
    loadWallpapers(false);
  };

  return (
    <div className="flex flex-col gap-4 p-4">
      {/* Filters */}
      <div className="flex items-center gap-2">
        <div className="relative flex-1">
          <Search className="absolute left-2.5 top-1/2 -translate-y-1/2 size-4 text-foreground-muted" />
          <Input
            placeholder="Search community wallpapers…"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            className="pl-9"
          />
        </div>
        {/* Radix Select rejects an empty item value, so "all" stands in for
            the empty filter. */}
        <Select
          value={typeFilter || "all"}
          onValueChange={(v) => setTypeFilter(v === "all" ? "" : (v as "shader" | "web"))}
        >
          <SelectTrigger className="w-32">
            <SelectValue placeholder="All types" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="all">All types</SelectItem>
            <SelectItem value="shader">Shader</SelectItem>
            <SelectItem value="web">Web</SelectItem>
          </SelectContent>
        </Select>
        <Select value={sort} onValueChange={(v) => setSort(v as "newest" | "popular")}>
          <SelectTrigger className="w-32">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="newest">Newest</SelectItem>
            <SelectItem value="popular">Popular</SelectItem>
          </SelectContent>
        </Select>
      </div>

      {/* Grid */}
      {loading && wallpapers.length === 0 ? (
        <div className="flex items-center justify-center py-16">
          <div className="size-8 animate-spin rounded-full border-2 border-border border-t-accent" />
        </div>
      ) : wallpapers.length === 0 ? (
        <div className="flex flex-col items-center gap-3 py-16 text-center">
          <Store className="size-12 text-foreground-muted/30" />
          <div>
            <p className="text-sm font-medium text-foreground-secondary">No wallpapers found</p>
            <p className="text-xs text-foreground-muted mt-1">
              Try different search terms or filters.
            </p>
          </div>
        </div>
      ) : (
        <>
          <div
            className={cn(
              "grid gap-3",
              "grid-cols-2 sm:grid-cols-3 lg:grid-cols-4"
            )}
          >
            {wallpapers.map((w) => (
              <StoreCard
                key={w.id}
                wallpaper={w}
                installed={installed[w.id] ?? false}
                onInstall={() => handleInstall(w)}
                onPlay={handlePlay}
              />
            ))}
          </div>

          {/* Load more */}
          {wallpapers.length >= LIMIT && (
            <div className="flex justify-center pt-2">
              <Button
                variant="outline"
                onClick={loadMore}
                disabled={loading}
              >
                {loading ? (
                  <RefreshCw className="mr-2 size-4 animate-spin" />
                ) : null}
                Load more
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );
});
