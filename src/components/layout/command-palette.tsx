import { useEffect, useState, useCallback } from "react";
import {
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from "@/components/ui/command";
import {
  Compass,
  Palette,
  Library,
  Settings,
  Play,
  Pause,
  Square,
  Shuffle,
  Heart,
  RefreshCw,
  FolderPlus,
  Keyboard,
} from "lucide-react";
import type { View } from "./app-shell";

interface CommandPaletteProps {
  onNavigate: (view: View) => void;
  onTogglePlay?: () => void;
  onStop?: () => void;
  onRandom?: () => void;
  onSync?: () => void;
  isPlaying?: boolean;
  hasWallpaper?: boolean;
}

export function CommandPalette({
  onNavigate,
  onTogglePlay,
  onStop,
  onRandom,
  onSync,
  isPlaying = false,
  hasWallpaper = false,
}: CommandPaletteProps) {
  const [open, setOpen] = useState(false);

  // Handle keyboard shortcut
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (e.key === "k" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        setOpen((open) => !open);
      }
    };

    document.addEventListener("keydown", down);
    return () => document.removeEventListener("keydown", down);
  }, []);

  const runCommand = useCallback((command: () => void) => {
    setOpen(false);
    command();
  }, []);

  return (
    <CommandDialog open={open} onOpenChange={setOpen}>
      <CommandInput placeholder="Type a command or search..." />
      <CommandList>
        <CommandEmpty>No results found.</CommandEmpty>

        {/* Navigation */}
        <CommandGroup heading="Navigation">
          <CommandItem onSelect={() => runCommand(() => onNavigate("library"))}>
            <Library className="mr-2 size-4" />
            <span>Library</span>
            <CommandShortcut>⌘1</CommandShortcut>
          </CommandItem>
          <CommandItem onSelect={() => runCommand(() => onNavigate("discover"))}>
            <Compass className="mr-2 size-4" />
            <span>Discover wallpapers</span>
            <CommandShortcut>⌘2</CommandShortcut>
          </CommandItem>
          <CommandItem onSelect={() => runCommand(() => onNavigate("studio"))}>
            <Palette className="mr-2 size-4" />
            <span>Studio</span>
            <CommandShortcut>⌘3</CommandShortcut>
          </CommandItem>
          <CommandItem onSelect={() => runCommand(() => onNavigate("settings"))}>
            <Settings className="mr-2 size-4" />
            <span>Settings</span>
            <CommandShortcut>⌘4</CommandShortcut>
          </CommandItem>
        </CommandGroup>

        <CommandSeparator />

        {/* Playback */}
        <CommandGroup heading="Playback">
          {hasWallpaper && onTogglePlay && (
            <CommandItem onSelect={() => runCommand(onTogglePlay)}>
              {isPlaying ? (
                <>
                  <Pause className="mr-2 size-4" />
                  <span>Pause Wallpaper</span>
                </>
              ) : (
                <>
                  <Play className="mr-2 size-4" />
                  <span>Resume Wallpaper</span>
                </>
              )}
              <CommandShortcut>Space</CommandShortcut>
            </CommandItem>
          )}
          {hasWallpaper && onStop && (
            <CommandItem onSelect={() => runCommand(onStop)}>
              <Square className="mr-2 size-4" />
              <span>Stop Wallpaper</span>
            </CommandItem>
          )}
          {onRandom && (
            <CommandItem onSelect={() => runCommand(onRandom)}>
              <Shuffle className="mr-2 size-4" />
              <span>Random Wallpaper</span>
              <CommandShortcut>R</CommandShortcut>
            </CommandItem>
          )}
        </CommandGroup>

        <CommandSeparator />

        {/* Library Actions */}
        <CommandGroup heading="Library">
          {onSync && (
            <CommandItem onSelect={() => runCommand(onSync)}>
              <RefreshCw className="mr-2 size-4" />
              <span>Sync Steam Subscriptions</span>
            </CommandItem>
          )}
          <CommandItem onSelect={() => runCommand(() => onNavigate("library"))}>
            <Heart className="mr-2 size-4" />
            <span>View Favorites</span>
          </CommandItem>
          <CommandItem onSelect={() => runCommand(() => onNavigate("library"))}>
            <FolderPlus className="mr-2 size-4" />
            <span>Create Collection</span>
          </CommandItem>
        </CommandGroup>

        <CommandSeparator />

        {/* Shortcuts Reference */}
        <CommandGroup heading="Keyboard Shortcuts">
          <CommandItem disabled>
            <Keyboard className="mr-2 size-4" />
            <span>Toggle Sidebar</span>
            <CommandShortcut>⌘B</CommandShortcut>
          </CommandItem>
          <CommandItem disabled>
            <Keyboard className="mr-2 size-4" />
            <span>Command Palette</span>
            <CommandShortcut>⌘K</CommandShortcut>
          </CommandItem>
        </CommandGroup>
      </CommandList>
    </CommandDialog>
  );
}
