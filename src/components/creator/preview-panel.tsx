import { useState, useEffect, useCallback, useRef } from "react";
import { Button } from "@/components/ui/button";
import { RefreshCw } from "lucide-react";
import { type CreatorWallpaper, type PreviewContent, generatePreviewHtml, saveCreatorPreview } from "@/types/tauri";
import { getAudioState } from "@/types/audio";
import { forgetLivePreview } from "@/components/wallpaper/live-preview";
import { toast } from "sonner";
import { isTauriContext } from "@/utils/env";
import { cn } from "@/lib/utils";
import { usePageVisible } from "@/hooks/usePageVisible";

// ── Aspect ratio presets ───────────────────────────────────────────────────

const ASPECT_RATIOS = [
  { label: "16:9",  value: "16 / 9"  },
  { label: "16:10", value: "16 / 10" },
  { label: "21:9",  value: "21 / 9"  },
  { label: "4:3",   value: "4 / 3"   },
  { label: "Free",  value: "free"    },
] as const;

export type AspectRatioValue = (typeof ASPECT_RATIOS)[number]["value"];

interface PreviewPanelProps {
  wallpaper: CreatorWallpaper;
  isActive: boolean;
  /** Increment to trigger a harness regeneration + iframe reload. */
  restartSignal?: number;
  /** CSS aspect-ratio string or "free". Controlled externally so visual editor can sync. */
  aspectRatio?: AspectRatioValue;
  onAspectRatioChange?: (v: AspectRatioValue) => void;
}

/** Projects whose preview frame was captured this session. */
const capturedPreviews = new Set<string>();

export function PreviewPanel({
  wallpaper,
  isActive,
  restartSignal,
  aspectRatio = "16 / 9",
  onAspectRatioChange,
}: PreviewPanelProps) {
  const [preview, setPreview] = useState<PreviewContent | null>(null);
  const [generating, setGenerating] = useState(false);
  const [nonce, setNonce] = useState(0);
  const [videoStatus, setVideoStatus] = useState<string | null>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const iframeRef = useRef<HTMLIFrameElement>(null);
  const mountedSignal = useRef(restartSignal);

  const load = useCallback(async () => {
    if (!isTauriContext()) return;
    setGenerating(true);
    try {
      const result = await generatePreviewHtml(wallpaper.path);
      forgetLivePreview(wallpaper.path); // hover previews pick up the edit too
      setPreview(result);
      setNonce((n) => n + 1);
    } catch (err) {
      toast.error(`Failed to generate preview: ${err}`);
    } finally {
      setGenerating(false);
    }
  }, [wallpaper.path]);

  useEffect(() => { load(); }, [load]);

  // A project without a preview image (shaders and scenes made in Studio)
  // gets one from the live preview: one rendered frame, saved as preview.png.
  useEffect(() => {
    if (!isActive || preview?.type !== "srcdoc" || wallpaper.manifest.preview) return;
    if (capturedPreviews.has(wallpaper.path)) return;
    const path = wallpaper.path;
    const timer = setTimeout(() => {
      const win = iframeRef.current?.contentWindow;
      const doc = iframeRef.current?.contentDocument;
      const canvas = doc?.querySelector("canvas");
      if (!win || !canvas || canvas.width < 2) return;
      // Read back inside a frame callback, after the wallpaper has drawn and
      // before the WebGL buffer is presented and cleared.
      win.requestAnimationFrame(() => {
        try {
          const scale = Math.min(1, 640 / canvas.width);
          const out = document.createElement("canvas");
          out.width = Math.round(canvas.width * scale);
          out.height = Math.round(canvas.height * scale);
          out.getContext("2d")?.drawImage(canvas, 0, 0, out.width, out.height);
          capturedPreviews.add(path);
          saveCreatorPreview(path, out.toDataURL("image/png")).catch((e) =>
            console.warn("Preview capture not saved:", e),
          );
        } catch (e) {
          console.warn("Preview capture failed:", e);
        }
      });
    }, 2500);
    return () => clearTimeout(timer);
  }, [isActive, preview, nonce, wallpaper.path, wallpaper.manifest.preview]);

  useEffect(() => {
    // Skip the signal value that was present on mount — only react to changes.
    if (restartSignal === mountedSignal.current) return;
    load();
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [restartSignal]);

  // Push audio state into the preview iframe via postMessage when the wallpaper
  // has audio reactivity enabled and audio capture is running.
  const pageVisible = usePageVisible();
  useEffect(() => {
    if (!isActive || !pageVisible || !wallpaper.manifest.audio || !isTauriContext()) return;
    const interval = setInterval(async () => {
      const iframe = iframeRef.current;
      if (!iframe?.contentWindow) return;
      try {
        const state = await getAudioState();
        if (!state.enabled) return;
        // Mirror mural-runtime: the manifest's audio_gain picks which set of
        // levels is primary; `raw` (fixed gain) is always available.
        const gain = wallpaper.manifest.audio_gain === "fixed" ? "fixed" : "auto";
        const primary = gain === "fixed" ? state.raw : state;
        iframe.contentWindow.postMessage(
          {
            type: "mural-audio",
            gain,
            bass: primary.bass,
            mid: primary.mid,
            high: primary.high,
            amplitude: primary.amplitude,
            bands: primary.bands,
            raw: state.raw,
          },
          "*",
        );
      } catch {
        // non-critical, ignore
      }
    }, 33);
    return () => clearInterval(interval);
  }, [isActive, pageVisible, wallpaper.manifest.audio, wallpaper.manifest.audio_gain, nonce]); // restart when iframe reloads (nonce)

  // React's `muted` prop doesn't always set the DOM attribute (known React bug).
  // Force it via the ref so autoPlay works without a user gesture.
  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    v.muted = true;
    v.play().catch(() => {/* autoplay blocked — user can click Reload */});
  }, [nonce, isActive]); // re-run when a new video element mounts (new nonce, or Studio shown again)

  const m = wallpaper.manifest;
  const fitStyle = m.fit === "cover" ? "cover" : m.fit === "contain" ? "contain" : "fill";

  const isFree = aspectRatio === "free";

  return (
    <div className="flex flex-col h-full overflow-hidden bg-black">
      {/* Preview area — letterboxed when an aspect ratio is selected */}
      <div className="relative flex-1 min-h-0 flex items-center justify-center overflow-hidden">
        <div
          className="relative overflow-hidden"
          style={
            isFree
              ? { width: "100%", height: "100%" }
              : { aspectRatio, width: "100%", maxHeight: "100%" }
          }
        >
          {generating && !preview && (
            <div className="absolute inset-0 flex items-center justify-center bg-black">
              <div className="size-5 animate-spin rounded-full border-2 border-border border-t-accent" />
            </div>
          )}
          {/* The live preview runs only while Studio is shown: hidden, its
              iframe or video is unmounted, and remounted on return. */}
          {!isActive ? null : preview?.type === "srcdoc" ? (
            <iframe
              ref={iframeRef}
              key={nonce}
              srcDoc={preview.content}
              className="absolute inset-0 w-full h-full border-0"
              title="Wallpaper Preview"
            />
          ) : preview?.type === "src" && m.type === "web" ? (
            <iframe
              ref={iframeRef}
              key={nonce}
              src={preview.url}
              className="absolute inset-0 w-full h-full border-0"
              title="Wallpaper Preview"
            />
          ) : preview?.type === "src" ? (
            <>
              <video
                ref={videoRef}
                key={nonce}
                src={preview.url}
                autoPlay
                playsInline
                loop={m.loop_video}
                className="absolute inset-0 w-full h-full"
                style={{ objectFit: fitStyle }}
                onLoadStart={() => setVideoStatus("loading…")}
                onLoadedMetadata={() => setVideoStatus(null)}
                onPlaying={() => setVideoStatus(null)}
                onError={(e) => {
                  const code = e.currentTarget.error?.code ?? "?";
                  const msg = e.currentTarget.error?.message ?? "";
                  setVideoStatus(`err ${code}: ${msg}`);
                }}
              />
              {videoStatus && (
                <div className="absolute top-1 left-1 bg-black/80 text-[10px] font-mono text-green-400 px-1.5 py-0.5 rounded z-10 max-w-[calc(100%-8px)] truncate">
                  {videoStatus}
                </div>
              )}
            </>
          ) : !generating ? (
            <div className="absolute inset-0 flex items-center justify-center">
              <p className="text-xs text-foreground-muted">No preview available</p>
            </div>
          ) : null}
        </div>
      </div>

      {/* Toolbar */}
      <div className="flex items-center justify-between gap-2 px-2 py-1 border-t border-border/50 shrink-0">
        {/* Aspect ratio picker */}
        <div className="flex items-center gap-0.5">
          {ASPECT_RATIOS.map((ar) => (
            <button
              key={ar.value}
              onClick={() => onAspectRatioChange?.(ar.value)}
              className={cn(
                "px-1.5 py-0.5 rounded text-[10px] font-mono transition-colors",
                aspectRatio === ar.value
                  ? "bg-accent/20 text-accent"
                  : "text-foreground-muted hover:text-foreground"
              )}
            >
              {ar.label}
            </button>
          ))}
        </div>

        <Button
          size="sm"
          variant="ghost"
          onClick={load}
          disabled={generating}
          className="h-6 px-2 text-xs"
        >
          <RefreshCw className={`mr-1 size-3 ${generating ? "animate-spin" : ""}`} />
          Reload
        </Button>
      </div>
    </div>
  );
}
