import { useState, useEffect, useRef } from "react";
import { Input } from "@/components/ui/input";
import { type CreatorWallpaper, type MuralManifest, saveCreatorManifest } from "@/types/tauri";
import { useAutoSave } from "@/hooks/useAutoSave";
import { toast } from "sonner";

interface MetadataPanelProps {
  wallpaper: CreatorWallpaper;
  onManifestUpdated?: (manifest: MuralManifest) => void;
}

export function MetadataPanel({ wallpaper, onManifestUpdated }: MetadataPanelProps) {
  const [title, setTitle] = useState(wallpaper.manifest.title);
  const [description, setDescription] = useState(wallpaper.manifest.description);
  const [author, setAuthor] = useState(wallpaper.manifest.author);
  const [tags, setTags] = useState(wallpaper.manifest.tags.join(", "));

  // Use refs so saveFn always sees current values without needing deps
  const titleRef = useRef(title);
  const descriptionRef = useRef(description);
  const authorRef = useRef(author);
  const tagsRef = useRef(tags);
  titleRef.current = title;
  descriptionRef.current = description;
  authorRef.current = author;
  tagsRef.current = tags;

  const wallpaperRef = useRef(wallpaper);
  wallpaperRef.current = wallpaper;

  const saveFn = async () => {
    const w = wallpaperRef.current;
    const updated: MuralManifest = {
      ...w.manifest,
      title: titleRef.current.trim(),
      description: descriptionRef.current.trim(),
      author: authorRef.current.trim(),
      tags: tagsRef.current.split(",").map((t) => t.trim()).filter(Boolean),
    };
    try {
      await saveCreatorManifest(w.path, updated);
      onManifestUpdated?.(updated);
    } catch (err) {
      toast.error(`Failed to save metadata: ${err}`);
      throw err;
    }
  };

  const { isDirty, isSaving, markDirty, reset } = useAutoSave(saveFn);

  // Reset form when wallpaper changes
  useEffect(() => {
    setTitle(wallpaper.manifest.title);
    setDescription(wallpaper.manifest.description);
    setAuthor(wallpaper.manifest.author);
    setTags(wallpaper.manifest.tags.join(", "));
    reset();
  }, [wallpaper.path]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="flex flex-col gap-4 overflow-y-auto p-4">
      <div className="flex items-center justify-between">
        <span className="text-xs font-medium uppercase tracking-wide text-foreground-muted">Info</span>
        <SaveDot isDirty={isDirty} isSaving={isSaving} />
      </div>

      <div className="space-y-1">
        <label className="text-xs text-foreground-muted">Title</label>
        <Input
          value={title}
          onChange={(e) => { setTitle(e.target.value); markDirty(); }}
        />
      </div>
      <div className="space-y-1">
        <label className="text-xs text-foreground-muted">Description</label>
        <textarea
          value={description}
          onChange={(e) => { setDescription(e.target.value); markDirty(); }}
          rows={3}
          placeholder="A brief description"
          className="w-full resize-none rounded-md border border-border bg-background px-3 py-2 text-sm text-foreground placeholder:text-foreground-muted focus:outline-none focus:ring-1 focus:ring-accent"
        />
      </div>
      <div className="space-y-1">
        <label className="text-xs text-foreground-muted">Author</label>
        <Input
          value={author}
          onChange={(e) => { setAuthor(e.target.value); markDirty(); }}
          placeholder="Your name"
        />
      </div>
      <div className="space-y-1">
        <label className="text-xs text-foreground-muted">Tags</label>
        <Input
          value={tags}
          onChange={(e) => { setTags(e.target.value); markDirty(); }}
          placeholder="animated, dark, abstract"
        />
        <p className="text-xs text-foreground-muted">Comma-separated</p>
      </div>
    </div>
  );
}

function SaveDot({ isDirty, isSaving }: { isDirty: boolean; isSaving: boolean }) {
  if (isSaving) return <span className="inline-block size-2 rounded-full bg-yellow-400 animate-pulse" title="Saving…" />;
  if (isDirty)  return <span className="inline-block size-2 rounded-full bg-yellow-400" title="Unsaved changes" />;
  return <span className="inline-block size-2 rounded-full bg-green-500" title="Saved" />;
}
