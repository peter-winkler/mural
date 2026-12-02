import { useEffect, useState } from "react";
import { cn } from "@/lib/utils";
import { type PreviewContent, generatePreviewHtml } from "@/types/tauri";
import { isTauriContext } from "@/utils/env";

/**
 * Live render of a Mural-native wallpaper (shader, scene, web or video),
 * layered over a card's still image while `active`.
 *
 * Only one runs at a time: a newer one stops the previous, so hovering
 * across a grid never stacks WebGL renderers. Rendering happens at the
 * element's own size, which keeps even heavy scenes cheap.
 */
export function LivePreview({
  path,
  active,
  className,
  delayMs = 200,
  priority = 0,
}: {
  /** Wallpaper directory holding mural.json. */
  path?: string;
  active: boolean;
  className?: string;
  /** Wait before starting, so sweeping the pointer across a grid starts nothing. */
  delayMs?: number;
  /** A higher one (the detail dialog) is never displaced by a lower one (a card behind it). */
  priority?: number;
}) {
  const [content, setContent] = useState<PreviewContent | null>(null);
  const [shown, setShown] = useState(false);

  useEffect(() => {
    if (!active || !path || !isTauriContext()) return;
    let cancelled = false;
    const token = {};
    const timer = setTimeout(async () => {
      try {
        const c = await cachedPreview(path);
        if (cancelled || !c) return;
        const won = claim(token, priority, () => {
          setContent(null);
          setShown(false);
        });
        if (won) setContent(c);
      } catch (e) {
        console.warn("Live preview unavailable:", e);
      }
    }, delayMs);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      release(token);
      setContent(null);
      setShown(false);
    };
  }, [active, path, delayMs, priority]);

  if (!content) return null;
  const layer = cn(
    "pointer-events-none absolute inset-0 size-full border-0 transition-opacity duration-300",
    shown ? "opacity-100" : "opacity-0",
    className,
  );
  if (content.type === "srcdoc") {
    return <iframe srcDoc={content.content} className={layer} title="Live preview" tabIndex={-1} onLoad={() => setShown(true)} />;
  }
  if (/\.(mp4|webm|mkv|mov)(\?|$)/i.test(content.url)) {
    return (
      <video
        src={content.url}
        className={cn(layer, "object-cover")}
        autoPlay
        muted
        loop
        playsInline
        onPlaying={() => setShown(true)}
      />
    );
  }
  return <iframe src={content.url} className={layer} title="Live preview" tabIndex={-1} onLoad={() => setShown(true)} />;
}

// ── One live preview at a time ───────────────────────────────────────────────

let owner: { token: object; priority: number; stop: () => void } | null = null;

/** Take the single live slot unless a higher-priority preview holds it. */
function claim(token: object, priority: number, stop: () => void): boolean {
  if (owner && owner.token !== token) {
    if (owner.priority > priority) return false;
    owner.stop();
  }
  owner = { token, priority, stop };
  return true;
}

function release(token: object) {
  if (owner?.token === token) owner = null;
}

// ── Recently generated previews ──────────────────────────────────────────────
// Scene previews inline their images, so they can be tens of MB: keep a few.

const recent = new Map<string, Promise<PreviewContent | null>>();
const KEEP = 4;

function cachedPreview(path: string): Promise<PreviewContent | null> {
  let p = recent.get(path);
  if (p) {
    recent.delete(path);
  } else {
    p = generatePreviewHtml(path);
    p.catch(() => recent.delete(path));
  }
  recent.set(path, p);
  while (recent.size > KEEP) recent.delete(recent.keys().next().value as string);
  return p;
}

/** Forget a cached preview (after the wallpaper was edited). */
export function forgetLivePreview(path: string) {
  recent.delete(path);
}
