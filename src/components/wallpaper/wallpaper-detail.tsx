import { useState, useMemo } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Progress } from "@/components/ui/progress";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Play,
  Heart,
  ExternalLink,
  Star,
  Users,
  Monitor,
  Tag,
  Eye,
  Loader2,
} from "lucide-react";
import { playsNative, fallbackReason, type WallpaperData, type Collection } from "./wallpaper-card";

function EngineSection({ wallpaper, onSetEngine, onConvert, onRemix }: {
  wallpaper: WallpaperData;
  onRemix?: (wallpaper: WallpaperData) => void;
  onSetEngine?: (wallpaper: WallpaperData, engine: "native" | "wallpaper_engine") => void;
  onConvert?: (wallpaper: WallpaperData) => void;
}) {
  const native = playsNative(wallpaper);
  const segment = (on: boolean) =>
    "px-3 py-1.5 text-xs transition-colors " +
    (on ? "bg-accent text-white" : "text-foreground-muted hover:text-foreground");
  return (
    <div className="space-y-2 rounded-lg border border-border bg-surface p-3">
      <p className="text-xs font-medium uppercase tracking-wide text-foreground-muted">Engine</p>
      {!wallpaper.workshopId ? (
        <p className="text-sm text-foreground-secondary">
          <span className="text-success">◆ Native.</span> Made for Mural; nothing to convert.
        </p>
      ) : wallpaper.nativePath ? (
        <>
          <div className="inline-flex overflow-hidden rounded-md border border-border">
            <button className={segment(native)} onClick={() => onSetEngine?.(wallpaper, "native")}>
              ◆ Native
            </button>
            <button className={segment(!native)} onClick={() => onSetEngine?.(wallpaper, "wallpaper_engine")}>
              ◇ Wallpaper Engine original
            </button>
          </div>
          {fallbackReason(wallpaper) ? (
            <div className="space-y-1 text-xs">
              <p className="text-warning">
                Playing the original automatically: the conversion left something out.
                Choose Native to play it anyway.
              </p>
              <ul className="list-disc space-y-0.5 pl-4 text-foreground-muted">
                {fallbackReason(wallpaper)!.slice(0, 3).map((p) => (
                  <li key={p} className="break-words">{p}</li>
                ))}
              </ul>
            </div>
          ) : (
            <p className="text-xs text-foreground-muted">
              Converted for Mural's own renderer. If it looks wrong, play the original;
              Mural remembers the choice for this wallpaper.
            </p>
          )}
          {onRemix && (
            <Button size="sm" variant="outline" onClick={() => onRemix(wallpaper)}>
              Remix in Studio
            </Button>
          )}
        </>
      ) : (
        <>
          <p className="text-sm text-foreground-secondary">
            <span className="text-warning">◇ Wallpaper Engine.</span> Plays through linux-wallpaperengine.
          </p>
          <p className="text-xs text-foreground-muted">
            Making it native gives a real desktop layer, the tray icon and pausing under
            fullscreen apps. The original is kept.
          </p>
          {onConvert && (
            <Button size="sm" variant="outline" onClick={() => onConvert(wallpaper)}>
              Make native
            </Button>
          )}
        </>
      )}
    </div>
  );
}

interface WallpaperDetailProps {
  wallpaper: WallpaperData | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  collections?: Collection[];
  onApply: (wallpaper: WallpaperData) => void;
  onPreview?: (wallpaper: WallpaperData) => void;
  onToggleFavorite?: (wallpaper: WallpaperData) => void;
  onAddToCollection?: (wallpaper: WallpaperData, collectionId: number) => void;
  onOpenInWorkshop?: (wallpaper: WallpaperData) => void;
  /** Choose which engine plays a converted Workshop wallpaper. */
  onSetEngine?: (wallpaper: WallpaperData, engine: "native" | "wallpaper_engine") => void;
  /** Convert a Workshop wallpaper so it can play natively. */
  onConvert?: (wallpaper: WallpaperData) => void;
  /** Copy the native version into a new Studio project. */
  onRemix?: (wallpaper: WallpaperData) => void;
}

export function WallpaperDetail({
  wallpaper,
  open,
  onOpenChange,
  onApply,
  onPreview,
  onToggleFavorite,
  onOpenInWorkshop,
  onSetEngine,
  onConvert,
  onRemix,
}: WallpaperDetailProps) {
  const [imageLoaded, setImageLoaded] = useState(false);

  // Convert local file paths to Tauri asset URLs
  const previewSrc = useMemo(() => {
    if (!wallpaper?.previewUrl) return undefined;
    // If it's already an HTTP URL, use it directly
    if (wallpaper.previewUrl.startsWith("http://") || wallpaper.previewUrl.startsWith("https://")) {
      return wallpaper.previewUrl;
    }
    // If it's a local file path, convert to asset URL
    if (wallpaper.previewUrl.startsWith("/")) {
      return convertFileSrc(wallpaper.previewUrl);
    }
    return wallpaper.previewUrl;
  }, [wallpaper?.previewUrl]);

  if (!wallpaper) return null;

  const isDownloading =
    wallpaper.downloadProgress !== undefined &&
    wallpaper.downloadProgress !== 0 &&
    wallpaper.downloadProgress < 100;
  const isSpinnerMode = wallpaper.downloadProgress === -1;

  const formatNumber = (num?: number) => {
    if (!num) return "0";
    if (num >= 1000000) return `${(num / 1000000).toFixed(1)}M`;
    if (num >= 1000) return `${(num / 1000).toFixed(1)}K`;
    return num.toString();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-4xl p-0 overflow-hidden">
        {/* Preview Image */}
        <div className="relative aspect-video bg-background">
          {!imageLoaded && (
            <div className="absolute inset-0 flex items-center justify-center">
              <div className="flex flex-col items-center gap-2 text-foreground-muted">
                <Eye className="size-12" />
                <span>Loading preview...</span>
              </div>
            </div>
          )}

          {previewSrc && (
            <img
              src={previewSrc}
              alt={wallpaper.title}
              className={cn(
                "size-full object-contain",
                !imageLoaded && "opacity-0"
              )}
              onLoad={() => setImageLoaded(true)}
            />
          )}

          {/* Download Progress Overlay */}
          {isDownloading && (
            <div className="absolute inset-x-0 bottom-0 bg-black/80 p-4">
              {isSpinnerMode ? (
                <div className="flex items-center justify-center gap-3">
                  <Loader2 className="size-5 animate-spin text-white" />
                  <span className="text-sm font-medium text-white">
                    {wallpaper.downloadMessage || "Downloading..."}
                  </span>
                </div>
              ) : (
                <div className="flex items-center gap-4">
                  <Progress
                    value={wallpaper.downloadProgress}
                    className="flex-1 h-2"
                  />
                  <span className="text-sm font-medium text-white">
                    {Math.round(wallpaper.downloadProgress || 0)}%
                  </span>
                </div>
              )}
            </div>
          )}

          {/* Type Badge */}
          {wallpaper.type && (
            <Badge
              variant="secondary"
              className="absolute left-4 top-4"
            >
              {wallpaper.type}
            </Badge>
          )}
        </div>

        {/* Content */}
        <div className="p-6">
          <DialogHeader className="mb-4">
            <DialogTitle className="text-xl">{wallpaper.title}</DialogTitle>
            {wallpaper.author && (
              <p className="text-sm text-foreground-muted">
                by {wallpaper.author}
              </p>
            )}
          </DialogHeader>

          {/* Stats */}
          <div className="flex flex-wrap gap-4 mb-6">
            {wallpaper.rating !== undefined && (
              <div className="flex items-center gap-1.5 text-sm">
                <Star className="size-4 fill-warning text-warning" />
                <span className="font-medium">{wallpaper.rating}%</span>
                <span className="text-foreground-muted">rating</span>
              </div>
            )}

            {wallpaper.subscriptions !== undefined && (
              <div className="flex items-center gap-1.5 text-sm">
                <Users className="size-4 text-foreground-muted" />
                <span className="font-medium">
                  {formatNumber(wallpaper.subscriptions)}
                </span>
                <span className="text-foreground-muted">subscribers</span>
              </div>
            )}

            {wallpaper.resolution && (
              <div className="flex items-center gap-1.5 text-sm">
                <Monitor className="size-4 text-foreground-muted" />
                <span>{wallpaper.resolution}</span>
              </div>
            )}

            {wallpaper.type && (
              <div className="flex items-center gap-1.5 text-sm">
                <Tag className="size-4 text-foreground-muted" />
                <span>{wallpaper.type}</span>
              </div>
            )}
          </div>

          {/* Engine: how a library wallpaper plays */}
          {wallpaper.origin && (
            <EngineSection wallpaper={wallpaper} onSetEngine={onSetEngine} onConvert={onConvert} onRemix={onRemix} />
          )}

          {/* Actions */}
          <div className="flex items-center gap-3">
            <Button
              size="lg"
              className="gap-2"
              onClick={() => onApply(wallpaper)}
              disabled={isDownloading}
            >
              <Play className="size-4" />
              {wallpaper.isDownloaded ? "Apply Wallpaper" : "Get & Set as wallpaper"}
            </Button>

            {onPreview && wallpaper.isDownloaded && (
              <Button
                variant="outline"
                size="lg"
                className="gap-2"
                onClick={() => onPreview(wallpaper)}
              >
                <Eye className="size-4" />
                Preview
              </Button>
            )}

            {onToggleFavorite && (
              <Button
                variant={wallpaper.isFavorite ? "default" : "outline"}
                size="lg"
                className={cn(
                  "gap-2",
                  wallpaper.isFavorite && "bg-accent/20 text-accent hover:bg-accent/30"
                )}
                onClick={() => onToggleFavorite(wallpaper)}
              >
                <Heart
                  className={cn(
                    "size-4",
                    wallpaper.isFavorite && "fill-current"
                  )}
                />
                {wallpaper.isFavorite ? "Favorited" : "Favorite"}
              </Button>
            )}

            {onOpenInWorkshop && wallpaper.workshopId && (
              <Button
                variant="outline"
                size="lg"
                className="gap-2"
                onClick={() => onOpenInWorkshop(wallpaper)}
              >
                <ExternalLink className="size-4" />
                Steam Workshop
              </Button>
            )}
          </div>

          {/* Downloaded status */}
          {wallpaper.isDownloaded && (
            <div className="mt-4 flex items-center gap-2 text-sm text-success">
              <div className="size-2 rounded-full bg-success" />
              Already in your library
            </div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
