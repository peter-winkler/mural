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
import type { WallpaperData, Collection } from "./wallpaper-card";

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
}

export function WallpaperDetail({
  wallpaper,
  open,
  onOpenChange,
  onApply,
  onPreview,
  onToggleFavorite,
  onOpenInWorkshop,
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

          {/* Actions */}
          <div className="flex items-center gap-3">
            <Button
              size="lg"
              className="gap-2"
              onClick={() => onApply(wallpaper)}
              disabled={isDownloading}
            >
              <Play className="size-4" />
              {wallpaper.isDownloaded ? "Apply Wallpaper" : "Download & Apply"}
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
