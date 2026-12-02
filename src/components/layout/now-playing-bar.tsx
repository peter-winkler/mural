import { cn } from "@/lib/utils";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  Play,
  Pause,
  Square,
  Shuffle,
  Heart,
  Image,
} from "lucide-react";

interface NowPlayingBarProps {
  wallpaper: {
    id: string;
    title: string;
    author?: string;
    previewUrl?: string;
    engine?: "native" | "wallpaper_engine";
  } | null;
  isPlaying: boolean;
  isFavorite?: boolean;
  onPlay: () => void;
  onPause: () => void;
  onStop: () => void;
  onRandom: () => void;
  onToggleFavorite?: () => void;
}

export function NowPlayingBar({
  wallpaper,
  isPlaying,
  isFavorite = false,
  onPlay,
  onPause,
  onStop,
  onRandom,
  onToggleFavorite,
}: NowPlayingBarProps) {
  return (
    <footer className="flex items-center h-16 px-4 border-t border-border bg-surface">
      {/* Wallpaper Info */}
      <div className="flex items-center gap-3 flex-1 min-w-0">
        {/* Thumbnail */}
        <div className="flex-shrink-0 size-10 rounded-md bg-background overflow-hidden flex items-center justify-center">
          {wallpaper?.previewUrl ? (
            <img
              src={wallpaper.previewUrl}
              alt={wallpaper.title}
              className="size-full object-cover"
            />
          ) : (
            <Image className="size-5 text-foreground-muted" />
          )}
        </div>

        {/* Title & Author */}
        <div className="min-w-0 flex-1">
          {wallpaper ? (
            <>
              <p className="text-sm font-medium truncate">{wallpaper.title}</p>
              <p className="text-xs text-foreground-muted truncate">
                {wallpaper.engine === "native" && (
                  <span className="text-success" title="Mural's own renderer">◆ Native</span>
                )}
                {wallpaper.engine === "wallpaper_engine" && (
                  <span className="text-warning" title="linux-wallpaperengine">◇ Wallpaper Engine</span>
                )}
                {wallpaper.engine && wallpaper.author && " · "}
                {wallpaper.author && `by ${wallpaper.author}`}
              </p>
            </>
          ) : (
            <p className="text-sm text-foreground-muted">No wallpaper active</p>
          )}
        </div>
      </div>

      {/* Status */}
      <div className="flex items-center gap-2 px-4">
        {wallpaper && (
          <span
            className={cn(
              "flex items-center gap-1.5 text-xs font-medium",
              isPlaying ? "text-success" : "text-foreground-muted"
            )}
          >
            <span
              className={cn(
                "size-1.5 rounded-full",
                isPlaying ? "bg-success animate-pulse" : "bg-foreground-muted"
              )}
            />
            {isPlaying ? "Playing" : "Paused"}
          </span>
        )}
      </div>

      {/* Controls */}
      <div className="flex items-center gap-1">
        <ControlButton
          icon={<Shuffle className="size-4" />}
          tooltip="Random wallpaper (R)"
          onClick={onRandom}
        />

        {isPlaying ? (
          <ControlButton
            icon={<Pause className="size-4" />}
            tooltip="Pause (Space)"
            onClick={onPause}
          />
        ) : (
          <ControlButton
            icon={<Play className="size-4" />}
            tooltip="Play (Space)"
            onClick={onPlay}
            disabled={!wallpaper}
          />
        )}

        <ControlButton
          icon={<Square className="size-4" />}
          tooltip="Stop"
          onClick={onStop}
          disabled={!wallpaper}
        />

        <ControlButton
          icon={<Heart className={cn("size-4", isFavorite && "fill-current")} />}
          tooltip={isFavorite ? "Remove from favorites" : "Add to favorites"}
          onClick={onToggleFavorite}
          disabled={!wallpaper}
          active={isFavorite}
        />
      </div>
    </footer>
  );
}

interface ControlButtonProps {
  icon: React.ReactNode;
  tooltip: string;
  onClick?: () => void;
  disabled?: boolean;
  active?: boolean;
}

function ControlButton({
  icon,
  tooltip,
  onClick,
  disabled,
  active,
}: ControlButtonProps) {
  return (
    <Tooltip delayDuration={300}>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className={cn(
            "text-foreground-secondary hover:text-foreground",
            active && "text-accent hover:text-accent"
          )}
          onClick={onClick}
          disabled={disabled}
        >
          {icon}
        </Button>
      </TooltipTrigger>
      <TooltipContent side="top">{tooltip}</TooltipContent>
    </Tooltip>
  );
}
