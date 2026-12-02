import { useState, useCallback, useMemo, useEffect } from "react";
import { localFileUrl } from "@/types/tauri";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  Play,
  MoreVertical,
  Heart,
  ExternalLink,
  Trash2,
  FolderPlus,
  Star,
  Eye,
  Loader2,
  UserMinus,
  ArrowRightLeft,
} from "lucide-react";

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
  return w.nativeFidelity?.level !== "major";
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

export interface Collection {
  id: number;
  name: string;
}

interface WallpaperCardProps {
  wallpaper: WallpaperData;
  collections?: Collection[];
  showWorkshopActions?: boolean;
  showLibraryActions?: boolean;
  onApply: (wallpaper: WallpaperData) => void;
  onPreview?: (wallpaper: WallpaperData) => void;
  onViewDetails: (wallpaper: WallpaperData) => void;
  onToggleFavorite?: (wallpaper: WallpaperData) => void;
  onUnsubscribe?: (wallpaper: WallpaperData) => void;
  onAddToCollection?: (wallpaper: WallpaperData, collectionId: number) => void;
  onOpenInWorkshop?: (wallpaper: WallpaperData) => void;
  onConvertToMural?: (wallpaper: WallpaperData) => void;
  /** Play the Wallpaper Engine original of a converted wallpaper. */
  onApplyOriginal?: (wallpaper: WallpaperData) => void;
  /** Delete a wallpaper made in Studio. */
  onDelete?: (wallpaper: WallpaperData) => void;
}

export function WallpaperCard({
  wallpaper,
  collections = [],
  showWorkshopActions = false,
  showLibraryActions = false,
  onApply,
  onPreview,
  onViewDetails,
  onToggleFavorite,
  onUnsubscribe,
  onAddToCollection,
  onOpenInWorkshop,
  onConvertToMural,
  onApplyOriginal,
  onDelete,
}: WallpaperCardProps) {
  const [imageLoaded, setImageLoaded] = useState(false);
  const [imageError, setImageError] = useState(false);
  const [isHovered, setIsHovered] = useState(false);

  // Convert local file paths to Tauri asset URLs
  const previewSrc = useMemo(() => {
    if (!wallpaper.previewUrl) return undefined;
    // If it's already an HTTP URL, use it directly
    if (wallpaper.previewUrl.startsWith("http://") || wallpaper.previewUrl.startsWith("https://")) {
      return wallpaper.previewUrl;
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

  const handleApply = useCallback(() => {
    onApply(wallpaper);
  }, [onApply, wallpaper]);

  const handlePreview = useCallback(() => {
    onPreview?.(wallpaper);
  }, [onPreview, wallpaper]);

  const handleViewDetails = useCallback(() => {
    onViewDetails(wallpaper);
  }, [onViewDetails, wallpaper]);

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
          style={{ contain: "layout style paint" }}
          onMouseEnter={() => setIsHovered(true)}
          onMouseLeave={() => setIsHovered(false)}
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
                loading="lazy"
                onLoad={() => setImageLoaded(true)}
                onError={() => setImageError(true)}
              />
            ) : (
              <div className="flex size-full items-center justify-center text-foreground-muted">
                <Eye className="size-8" />
              </div>
            )}

            {/* Hover Overlay */}
            <div
              className={cn(
                "absolute inset-0 flex items-center justify-center gap-2 bg-black/60 transition-opacity",
                isHovered ? "opacity-100" : "opacity-0"
              )}
            >
              <Button
                variant="default"
                size="sm"
                className="gap-1.5"
                onClick={handleApply}
                disabled={isDownloading}
              >
                <Play className="size-3.5" />
                {wallpaper.isDownloaded ? "Apply" : "Get & set"}
              </Button>

              {onPreview && wallpaper.isDownloaded && (
                <Tooltip>
                  <TooltipTrigger asChild>
                    <Button
                      variant="secondary"
                      size="icon"
                      className="size-8"
                      onClick={handlePreview}
                    >
                      <Eye className="size-4" />
                    </Button>
                  </TooltipTrigger>
                  <TooltipContent>Preview</TooltipContent>
                </Tooltip>
              )}

              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    variant="secondary"
                    size="icon"
                    className="size-8"
                    onClick={handleViewDetails}
                  >
                    <MoreVertical className="size-4" />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>View Details</TooltipContent>
              </Tooltip>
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
            {showWorkshopActions && wallpaper.isDownloaded && (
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

      {/* Context Menu */}
      <ContextMenuContent className="w-48">
        <ContextMenuItem onClick={handleApply} disabled={isDownloading}>
          <Play className="mr-2 size-4" />
          {wallpaper.isDownloaded ? "Apply Wallpaper" : "Get & Set as wallpaper"}
        </ContextMenuItem>

        {onApplyOriginal && playsNative(wallpaper) && wallpaper.workshopId && (
          <ContextMenuItem onClick={() => onApplyOriginal(wallpaper)}>
            <Play className="mr-2 size-4" />
            Apply Wallpaper Engine Original
          </ContextMenuItem>
        )}

        <ContextMenuItem onClick={handleViewDetails}>
          <Eye className="mr-2 size-4" />
          View Details
        </ContextMenuItem>

        {onPreview && wallpaper.isDownloaded && (
          <ContextMenuItem onClick={handlePreview}>
            <Eye className="mr-2 size-4" />
            Preview Wallpaper
          </ContextMenuItem>
        )}

        {/* Separator before favorites/collections section */}
        {(onToggleFavorite || (collections.length > 0 && onAddToCollection)) && (
          <ContextMenuSeparator />
        )}

        {onToggleFavorite && (
          <ContextMenuItem onClick={() => onToggleFavorite(wallpaper)}>
            <Heart
              className={cn(
                "mr-2 size-4",
                wallpaper.isFavorite && "fill-current"
              )}
            />
            {wallpaper.isFavorite ? "Remove from Favorites" : "Add to Favorites"}
          </ContextMenuItem>
        )}

        {collections.length > 0 && onAddToCollection && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <FolderPlus className="mr-2 size-4" />
              Add to Collection
            </ContextMenuSubTrigger>
            <ContextMenuSubContent className="w-40">
              {collections.map((collection) => (
                <ContextMenuItem
                  key={collection.id}
                  onClick={() => onAddToCollection(wallpaper, collection.id)}
                >
                  {collection.name}
                </ContextMenuItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}

        {showWorkshopActions && onOpenInWorkshop && wallpaper.workshopId && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem onClick={() => onOpenInWorkshop(wallpaper)}>
              <ExternalLink className="mr-2 size-4" />
              Open in Steam Workshop
            </ContextMenuItem>
          </>
        )}

        {showLibraryActions && onUnsubscribe && wallpaper.workshopId && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem
              onClick={() => onUnsubscribe(wallpaper)}
              className="text-error focus:text-error"
            >
              <Trash2 className="mr-2 size-4" />
              Unsubscribe & Delete
            </ContextMenuItem>
          </>
        )}

        {onConvertToMural && wallpaper.isDownloaded && wallpaper.workshopId && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem onClick={() => onConvertToMural(wallpaper)}>
              <ArrowRightLeft className="mr-2 size-4" />
              {wallpaper.nativePath ? "Reconvert to Mural" : "Convert to Mural"}
            </ContextMenuItem>
          </>
        )}

        {onDelete && !wallpaper.workshopId && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem
              onClick={() => onDelete(wallpaper)}
              className="text-error focus:text-error"
            >
              <Trash2 className="mr-2 size-4" />
              Delete Wallpaper
            </ContextMenuItem>
          </>
        )}

        {showWorkshopActions && onUnsubscribe && wallpaper.workshopId && wallpaper.isDownloaded && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem
              onClick={() => onUnsubscribe(wallpaper)}
              className="text-error focus:text-error"
            >
              <UserMinus className="mr-2 size-4" />
              Unsubscribe
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

// Skeleton variant for loading states
export function WallpaperCardSkeleton() {
  return (
    <div className="flex flex-col overflow-hidden rounded-lg border border-border bg-surface">
      <Skeleton className="aspect-video" />
      <div className="flex flex-col gap-2 p-3">
        <Skeleton className="h-4 w-3/4" />
        <Skeleton className="h-3 w-1/2" />
      </div>
    </div>
  );
}
