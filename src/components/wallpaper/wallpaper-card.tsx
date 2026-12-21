import { memo, useState, useMemo, useEffect } from "react";
import { LivePreview } from "./live-preview";
import { useHover } from "@/hooks/useHover";
import { localFileUrl } from "@/types/tauri";
import { steamThumbnailUrl } from "@/lib/steam-image";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  WallpaperActionItems,
  automaticPlaysNative,
  wallpaperActions,
  type WallpaperActionHandlers,
} from "./wallpaper-actions";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { Play, MoreVertical, Heart, Star, Eye, Loader2 } from "lucide-react";

export interface WallpaperData {
  id: string;
  workshopId?: string;
  title: string;
  author?: string;
  previewUrl?: string;
  rating?: number;
  subscriptions?: number;
  isDownloaded?: boolean;
  isFavorite?: boolean;
  downloadProgress?: number;
  downloadMessage?: string;
  type?: string;
  resolution?: string;
  /** Where it came from: a Steam Workshop item, made in Studio, or the Store. */
  origin?: "steam" | "mine" | "store";
  /** Directory of the native (converted or Mural-made) version, if any. */
  nativePath?: string;
  /** Play the Wallpaper Engine original although a native version exists. */
  preferOriginal?: boolean;
  /** Play the native version even though its conversion was rated major. */
  preferNative?: boolean;
  /** Fidelity verdict of the native version. */
  nativeFidelity?: { level: "faithful" | "minor" | "major"; problems?: string[] };
}

/** Whether Apply plays Mural's own renderer for this wallpaper (mirrors
 *  fidelity::plays_native in the backend). */
export function playsNative(w: WallpaperData): boolean {
  if (!w.nativePath) return false;
  if (w.preferNative) return true;
  if (w.preferOriginal) return false;
  return automaticPlaysNative(w);
}

/** Why the original plays automatically, when it does: the conversion's problems. */
export function fallbackReason(w: WallpaperData): string[] | null {
  if (!w.nativePath || w.preferNative || w.preferOriginal) return null;
  return w.nativeFidelity?.level === "major" ? (w.nativeFidelity.problems ?? []) : null;
}

const ORIGIN_LABEL: Record<NonNullable<WallpaperData["origin"]>, string> = {
  steam: "Steam Workshop",
  mine: "Made by me",
  store: "Mural Store",
};

/** Contained like before (layout, style, paint), and skipped entirely while
 *  scrolled out of view; `auto` remembers the card's last rendered height so
 *  the scrollbar stays steady. */
const OFFSCREEN_CHEAP: React.CSSProperties = {
  contentVisibility: "auto",
  containIntrinsicSize: "auto 300px auto 260px",
};

export interface Collection {
  id: number;
  name: string;
}

interface WallpaperCardProps {
  wallpaper: WallpaperData;
  collections?: Collection[];
  /** Discover: mark items already in the Library. */
  showInLibraryBadge?: boolean;
  actions: WallpaperActionHandlers;
}

/** Field-by-field: callers rebuild card data each render, so object identity says little. */
function sameWallpaperData(a: WallpaperData, b: WallpaperData): boolean {
  if (a === b) return true;
  const keys = Object.keys(a) as (keyof WallpaperData)[];
  return keys.length === Object.keys(b).length && keys.every((k) => a[k] === b[k]);
}

function sameCardProps(a: WallpaperCardProps, b: WallpaperCardProps): boolean {
  return (
    a.actions === b.actions &&
    a.collections === b.collections &&
    a.showInLibraryBadge === b.showInLibraryBadge &&
    sameWallpaperData(a.wallpaper, b.wallpaper)
  );
}

/** Memoised: a grid re-renders only the cards whose data changed. Pass stable
 *  `actions` and `collections` (see useStableHandlers). */
export const WallpaperCard = memo(function WallpaperCard({
  wallpaper,
  collections = [],
  showInLibraryBadge = false,
  actions,
}: WallpaperCardProps) {
  const [imageLoaded, setImageLoaded] = useState(false);
  const [imageError, setImageError] = useState(false);
  const { hovered: isHovered, bind: hoverBind } = useHover<HTMLDivElement>();

  // Convert local file paths to Tauri asset URLs
  const previewSrc = useMemo(() => {
    if (!wallpaper.previewUrl) return undefined;
    // A remote URL: Steam's CDN is asked for a card-sized image
    if (wallpaper.previewUrl.startsWith("http://") || wallpaper.previewUrl.startsWith("https://")) {
      return steamThumbnailUrl(wallpaper.previewUrl);
    }
    // If it's a local file path, serve via the in-process file server
    if (wallpaper.previewUrl.startsWith("/")) {
      return localFileUrl(wallpaper.previewUrl);
    }
    return wallpaper.previewUrl;
  }, [wallpaper.previewUrl]);

  // Reset error/loaded state when the preview URL changes
  useEffect(() => {
    setImageError(false);
    setImageLoaded(false);
  }, [previewSrc]);

  // Download in progress: either spinner mode (-1) or progress (0-100)
  const isDownloading = wallpaper.downloadProgress !== undefined &&
    wallpaper.downloadProgress !== 0 &&
    wallpaper.downloadProgress < 100;
  const isSpinnerMode = wallpaper.downloadProgress === -1;

  const menu = wallpaperActions(wallpaper, actions, collections, isDownloading);
  const preview = menu.find((m) => m.id === "preview");
  const livePath = playsNative(wallpaper) ? wallpaper.nativePath : undefined;

  const formatNumber = (num?: number) => {
    if (!num) return "0";
    if (num >= 1000000) return `${(num / 1000000).toFixed(1)}M`;
    if (num >= 1000) return `${(num / 1000).toFixed(1)}K`;
    return num.toString();
  };

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          className="group relative flex flex-col overflow-hidden rounded-lg border border-border bg-surface transition-shadow hover:border-border hover:shadow-lg"
          style={OFFSCREEN_CHEAP}
          {...hoverBind}
        >
          {/* Preview Image - 16:9 aspect ratio, scales with card width */}
          <div className="relative aspect-video overflow-hidden bg-background">
            {!imageLoaded && !imageError && (
              <Skeleton className="absolute inset-0" />
            )}

            {previewSrc && !imageError ? (
              <img
                src={previewSrc}
                alt={wallpaper.title}
                className={cn(
                  "size-full object-cover transition-transform duration-300",
                  isHovered && "scale-105",
                  !imageLoaded && "opacity-0"
                )}
                width={480}
                height={270}
                loading="lazy"
                decoding="async"
                onLoad={() => setImageLoaded(true)}
                onError={() => setImageError(true)}
              />
            ) : (
              <div className="flex size-full items-center justify-center text-foreground-muted">
                <Eye className="size-8" />
              </div>
            )}

            {/* Mural-native wallpapers play live while hovered */}
            <LivePreview path={livePath} active={isHovered} />

            {/* Hover Overlay */}
            <div
              className={cn(
                "absolute inset-0 flex items-center justify-center gap-2 transition-opacity",
                livePath ? "bg-black/25" : "bg-black/60",
                isHovered ? "opacity-100" : "opacity-0"
              )}
            >
              <Button
                variant="default"
                size="sm"
                className="gap-1.5"
                onClick={() => actions.onApply(wallpaper)}
                disabled={isDownloading}
              >
                <Play className="size-3.5" />
                Set
              </Button>

              {preview && (
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button variant="secondary" size="icon" className="size-8" onClick={preview.run}>
                      <Eye className="size-4" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>Preview</TooltipContent>
                </Tooltip>
              )}

              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button variant="secondary" size="icon" className="size-8" aria-label="More actions">
                    <MoreVertical className="size-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-60">
                  <WallpaperActionItems actions={menu} menu="dropdown" />
                </DropdownMenuContent>
              </DropdownMenu>
            </div>

            {/* Download Progress */}
            {isDownloading && (
              <div className="absolute inset-x-0 bottom-0 bg-black/80 p-2">
                {isSpinnerMode ? (
                  <div className="flex items-center justify-center gap-2">
                    <Loader2 className="size-4 animate-spin text-white" />
                    <p className="text-xs text-white">{wallpaper.downloadMessage || "Downloading..."}</p>
                  </div>
                ) : (
                  <>
                    <Progress value={wallpaper.downloadProgress} className="h-1.5" />
                    <p className="mt-1 text-center text-xs text-white">
                      {Math.round(wallpaper.downloadProgress || 0)}%
                    </p>
                  </>
                )}
              </div>
            )}

            {/* Type Badge */}
            {wallpaper.type && (
              <Badge
                variant="secondary"
                className="absolute left-2 top-2 text-[10px]"
              >
                {wallpaper.type}
              </Badge>
            )}

            {/* In Discover: already in your Library */}
            {showInLibraryBadge && wallpaper.isDownloaded && (
              <div className="absolute right-2 top-2">
                <Badge variant="success" className="text-[10px]">
                  In library
                </Badge>
              </div>
            )}
          </div>

          {/* Card Info */}
          <div className="flex flex-col gap-0.5 p-3">
            <div className="flex items-start justify-between gap-2">
              <h3 className="line-clamp-1 text-sm font-medium" title={wallpaper.title}>
                {wallpaper.title}
              </h3>
              {wallpaper.isFavorite && (
                <Heart className="size-4 shrink-0 fill-accent text-accent" />
              )}
            </div>

            <div className="flex items-center justify-between text-xs text-foreground-muted">
              <span className="truncate">
                {wallpaper.author ? `by ${wallpaper.author}` : "Unknown author"}
              </span>

              {wallpaper.rating !== undefined && (
                <div className="flex items-center gap-1 shrink-0">
                  <Star className="size-3 fill-warning text-warning" />
                  <span>{wallpaper.rating}%</span>
                </div>
              )}
            </div>

            {/* Library cards: where it came from, and how it plays */}
            {wallpaper.origin && (
              <div className="flex items-center justify-between gap-2 text-[11px]">
                <span className="text-foreground-muted">{ORIGIN_LABEL[wallpaper.origin]}</span>
                {playsNative(wallpaper) ? (
                  <span className="shrink-0 text-success" title="Plays in Mural's own renderer">◆ Native</span>
                ) : (
                  <span className="shrink-0 text-warning" title="Plays through linux-wallpaperengine">◇ Wallpaper Engine</span>
                )}
              </div>
            )}

            {/* Workshop stats */}
            {wallpaper.subscriptions !== undefined && (
              <div className="mt-1 flex items-center gap-2 text-xs text-foreground-muted">
                <span>{formatNumber(wallpaper.subscriptions)} subs</span>
                {wallpaper.resolution && (
                  <>
                    <span>·</span>
                    <span>{wallpaper.resolution}</span>
                  </>
                )}
              </div>
            )}
          </div>
        </div>
      </ContextMenuTrigger>

      <ContextMenuContent className="w-60">
        <WallpaperActionItems actions={menu} menu="context" />
      </ContextMenuContent>
    </ContextMenu>
  );
}, sameCardProps);

// Skeleton variant for loading states; pulses, since it shows only while the grid loads
export function WallpaperCardSkeleton() {
  return (
    <div className="flex animate-pulse flex-col overflow-hidden rounded-lg border border-border bg-surface">
      <Skeleton className="aspect-video" />
      <div className="flex flex-col gap-2 p-3">
        <Skeleton className="h-4 w-3/4" />
        <Skeleton className="h-3 w-1/2" />
      </div>
    </div>
  );
}
