import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { MoreVertical, Trash2, Play, Upload } from "lucide-react";
import { cn } from "@/lib/utils";
import { type CreatorWallpaper, localFileUrl } from "@/types/tauri";
import { LivePreview } from "@/components/wallpaper/live-preview";
import { useState } from "react";
import { wallpaperTypeIcon } from "./utils";

interface WallpaperListItemProps {
  wallpaper: CreatorWallpaper;
  isSelected: boolean;
  onSelect: () => void;
  onDelete: () => void;
  onPlay: () => void;
  onPublish?: () => void;
}

export function WallpaperListItem({
  wallpaper,
  isSelected,
  onSelect,
  onDelete,
  onPlay,
  onPublish,
}: WallpaperListItemProps) {
  const [hovered, setHovered] = useState(false);
  const [imageFailed, setImageFailed] = useState(false);
  const preview = wallpaper.manifest.preview;
  return (
    <div
      className={cn(
        "group flex items-center gap-2 rounded-md px-2 py-1.5 cursor-pointer transition-colors",
        isSelected
          ? "bg-accent/15 text-accent"
          : "hover:bg-surface-hover text-foreground-secondary hover:text-foreground"
      )}
      onClick={onSelect}
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <div className="relative aspect-video w-12 shrink-0 overflow-hidden rounded-sm bg-background">
        {preview && !imageFailed ? (
          <img
            src={localFileUrl(`${wallpaper.path}/${preview}`)}
            alt=""
            className="size-full object-cover"
            loading="lazy"
            onError={() => setImageFailed(true)}
          />
        ) : (
          <div className="flex size-full items-center justify-center">
            {wallpaperTypeIcon(wallpaper.manifest.type)}
          </div>
        )}
        <LivePreview path={wallpaper.path} active={hovered} />
      </div>
      <span className="flex-1 truncate text-sm">{wallpaper.manifest.title}</span>
      <div
        className="flex items-center gap-0.5 opacity-0 group-hover:opacity-100"
        onClick={(e) => e.stopPropagation()}
      >
        <Button
          variant="ghost"
          size="icon"
          className="size-6"
          title="Set as wallpaper"
          onClick={onPlay}
        >
          <Play className="size-3" />
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon" className="size-6">
              <MoreVertical className="size-3" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {onPublish && (
              <DropdownMenuItem onClick={onPublish}>
                <Upload className="mr-2 size-4" />
                Publish to Mural Store
              </DropdownMenuItem>
            )}
            <DropdownMenuItem
              className="text-destructive focus:text-destructive"
              onClick={onDelete}
            >
              <Trash2 className="mr-2 size-4" />
              Delete project
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>
  );
}
