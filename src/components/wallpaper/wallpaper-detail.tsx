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
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Star, Users, Monitor, Tag, Eye, Loader2 } from "lucide-react";
import { playsNative, fallbackReason, type WallpaperData, type Collection } from "./wallpaper-card";
import { LivePreview } from "./live-preview";
import {
  automaticPlaysNative,
  engineChoice,
  wallpaperActions,
  wallpaperKind,
  type EngineChoice,
  type WallpaperActionHandlers,
} from "./wallpaper-actions";

function EngineSection({ wallpaper, onSetEngine }: {
  wallpaper: WallpaperData;
  onSetEngine?: (wallpaper: WallpaperData, engine: EngineChoice) => void;
}) {
  const kind = wallpaperKind(wallpaper);
  const choice = engineChoice(wallpaper);
  const segment = (on: boolean) =>
    "px-3 py-1.5 text-xs transition-colors " +
    (on ? "bg-accent text-white" : "text-foreground-muted hover:text-foreground");
  const reason = fallbackReason(wallpaper);
  return (
    <div className="mb-4 space-y-2 rounded-lg border border-border bg-surface p-3">
      <p className="text-xs font-medium uppercase tracking-wide text-foreground-muted">Play with</p>
      {kind === "own" || kind === "store" ? (
        <p className="text-sm text-foreground-secondary">
          <span className="text-success">◆ Native.</span> Made for Mural; nothing to convert.
        </p>
      ) : kind === "native" ? (
        <>
          <div className="inline-flex overflow-hidden rounded-md border border-border" role="radiogroup">
            {([
              ["automatic", `Automatic (${automaticPlaysNative(wallpaper) ? "native" : "Wallpaper Engine"})`],
              ["native", "◆ Native"],
              ["wallpaper_engine", "◇ Wallpaper Engine"],
            ] as [EngineChoice, string][]).map(([key, label]) => (
              <button
                key={key}
                role="radio"
                aria-checked={choice === key}
                className={segment(choice === key)}
                onClick={() => onSetEngine?.(wallpaper, key)}
              >
                {label}
              </button>
            ))}
          </div>
          {reason ? (
            <div className="space-y-1 text-xs">
              <p className="text-warning">
                Playing the original: the conversion left something out. Choose Native to play it anyway.
              </p>
              <ul className="list-disc space-y-0.5 pl-4 text-foreground-muted">
                {reason.slice(0, 3).map((p) => (
                  <li key={p} className="break-words">{p}</li>
                ))}
              </ul>
            </div>
          ) : (
            <p className="text-xs text-foreground-muted">
              {playsNative(wallpaper) ? "Plays in Mural's own renderer." : "Plays through linux-wallpaperengine."}{" "}
              Automatic plays the native version unless its conversion left something out.
            </p>
          )}
        </>
      ) : (
        <>
          <p className="text-sm text-foreground-secondary">
            <span className="text-warning">◇ Wallpaper Engine.</span> Plays through linux-wallpaperengine.
          </p>
          <p className="text-xs text-foreground-muted">
            Make native for a real desktop layer, the tray icon and pausing under fullscreen
            apps. The original is kept.
          </p>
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
  actions: WallpaperActionHandlers;
}

export function WallpaperDetail({
  wallpaper,
  open,
  onOpenChange,
  collections = [],
  actions,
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
  const livePath = wallpaper && playsNative(wallpaper) ? wallpaper.nativePath : undefined;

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

          {/* Mural-native wallpapers play live while the dialog is open */}
          <LivePreview path={livePath} active={open} delayMs={0} priority={1} className="object-contain" />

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

          {wallpaper.origin && wallpaperKind(wallpaper) !== "discover" && (
            <EngineSection wallpaper={wallpaper} onSetEngine={actions.onSetEngine} />
          )}

          {/* Actions: the same list as the card's menus */}
          <div className="flex flex-wrap items-center gap-2">
            {wallpaperActions(wallpaper, actions, collections, isDownloading)
              .filter((a) => a.id !== "details" && a.id !== "engine")
              .map((a) => {
                const Icon = a.icon;
                const look = cn(
                  "gap-2",
                  a.danger && "text-error hover:text-error",
                  a.active && "bg-accent/20 text-accent hover:bg-accent/30",
                );
                if (a.choices) {
                  return (
                    <DropdownMenu key={a.id}>
                      <DropdownMenuTrigger asChild>
                        <Button variant="outline" className={look} data-action={a.id}>
                          <Icon className="size-4" />
                          {a.label}…
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent>
                        {a.choices.map((c) => (
                          <DropdownMenuItem key={c.key} onClick={c.run}>{c.label}</DropdownMenuItem>
                        ))}
                      </DropdownMenuContent>
                    </DropdownMenu>
                  );
                }
                return (
                  <Button
                    key={a.id}
                    variant={a.id === "set" ? "default" : "outline"}
                    className={look}
                    disabled={a.disabled}
                    onClick={a.run}
                    title={a.hint}
                    data-action={a.id}
                  >
                    <Icon className={cn("size-4", a.active && "fill-current")} />
                    {a.label}
                  </Button>
                );
              })}
          </div>

          {/* Discover: already in your Library */}
          {!wallpaper.origin && wallpaper.isDownloaded && (
            <div className="mt-4 flex items-center gap-2 text-sm text-success">
              <div className="size-2 rounded-full bg-success" />
              In your library
            </div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
