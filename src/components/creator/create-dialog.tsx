import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { cn } from "@/lib/utils";
import { type CreatorWallpaper, type WallpaperTypeStr, createWallpaper } from "@/types/tauri";
import { toast } from "sonner";

interface CreateDialogProps {
  open: boolean;
  onClose: () => void;
  onCreated: (wallpaper: CreatorWallpaper) => void;
}

export function CreateDialog({ open, onClose, onCreated }: CreateDialogProps) {
  const [title, setTitle] = useState("");
  const [type, setType] = useState<WallpaperTypeStr>("shader");
  const [creating, setCreating] = useState(false);

  const handleCreate = async () => {
    if (!title.trim()) return;
    setCreating(true);
    try {
      const wallpaper = await createWallpaper(title.trim(), type);
      onCreated(wallpaper);
      setTitle("");
      setType("shader");
      onClose();
    } catch (err) {
      toast.error(`Failed to create wallpaper: ${err}`);
    } finally {
      setCreating(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={(v) => !v && onClose()}>
      <DialogContent className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>New Wallpaper</DialogTitle>
        </DialogHeader>
        <div className="space-y-4 py-2">
          <div className="space-y-1">
            <label className="text-sm text-foreground-secondary">Title</label>
            <Input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="My Awesome Wallpaper"
              onKeyDown={(e) => e.key === "Enter" && handleCreate()}
              autoFocus
            />
          </div>
          <div className="space-y-1">
            <label className="text-sm text-foreground-secondary">Type</label>
            <div className="grid grid-cols-2 gap-2">
              {(
                [
                  { value: "shader", label: "GLSL Shader" },
                  { value: "web",    label: "Web (HTML/JS)" },
                  { value: "video",  label: "Video (MP4)" },
                  { value: "scene",  label: "Scene (Layers)" },
                ] as { value: WallpaperTypeStr; label: string }[]
              ).map(({ value: t, label }) => (
                <button
                  key={t}
                  onClick={() => setType(t)}
                  className={cn(
                    "rounded-md border px-3 py-2 text-sm transition-colors",
                    type === t
                      ? "border-accent bg-accent/10 text-accent"
                      : "border-border bg-surface text-foreground-secondary hover:border-accent/50"
                  )}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={onClose} disabled={creating}>
            Cancel
          </Button>
          <Button onClick={handleCreate} disabled={!title.trim() || creating}>
            {creating ? "Creating…" : "Create"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
