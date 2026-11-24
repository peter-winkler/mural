import { cn } from "@/lib/utils";
import { type CreatorWallpaper, type LayerDef, type LayerTransform, type MuralManifest } from "@/types/tauri";
import { type AspectRatioValue, PreviewPanel } from "./preview-panel";
import { CodeEditor } from "./code-editor";
import { SceneLayerEditor } from "./scene-layer-editor";
import { SceneVisualEditor } from "./scene-visual-editor";

interface CenterPanelProps {
  wallpaper: CreatorWallpaper;
  isActive: boolean;
  isScene: boolean;
  selectedLayer: LayerDef | null;
  centerTab: "visual" | "preview" | "code";
  setCenterTab: (tab: "visual" | "preview" | "code") => void;
  previewRestartSignal: number;
  previewAspect: AspectRatioValue;
  setPreviewAspect: (a: AspectRatioValue) => void;
  selectedLayerId: string | null;
  onLayerSelect: (id: string) => void;
  onTransformChange: (layerId: string, transform: LayerTransform) => void;
  onTransformCommit: (layerId: string, transform: LayerTransform) => void;
  onManifestUpdated: (manifest: MuralManifest) => void;
  onSaved: () => void;
}

export function CenterPanel({
  wallpaper,
  isActive,
  isScene,
  selectedLayer,
  centerTab,
  setCenterTab,
  previewRestartSignal,
  previewAspect,
  setPreviewAspect,
  selectedLayerId,
  onLayerSelect,
  onTransformChange,
  onTransformCommit,
  onSaved,
}: CenterPanelProps) {
  return (
    <div className="flex flex-1 flex-col overflow-hidden">
      {isScene ? (
        <>
          {/* Scene: Viewport / Preview / Editor tabs */}
          <div className="flex border-b border-border shrink-0">
            {(["visual", "preview", "code"] as const).map((tab) => {
              if (tab === "code" && selectedLayer?.type !== "shader") return null;
              const label =
                tab === "visual"  ? "Viewport" :
                tab === "preview" ? "Preview"  :
                "Editor";
              return (
                <button
                  key={tab}
                  onClick={() => setCenterTab(tab)}
                  className={cn(
                    "px-3 py-1 text-xs transition-colors",
                    centerTab === tab
                      ? "border-b-2 border-accent text-accent"
                      : "text-foreground-muted hover:text-foreground"
                  )}
                >
                  {label}
                </button>
              );
            })}
          </div>

          <div className="flex flex-1 flex-col overflow-hidden">
            {centerTab === "code" && selectedLayer?.type === "shader" ? (
              <SceneLayerEditor
                wallpaper={wallpaper}
                layer={selectedLayer}
                onSaved={onSaved}
              />
            ) : centerTab === "preview" ? (
              <PreviewPanel
                wallpaper={wallpaper}
                isActive={isActive}
                restartSignal={previewRestartSignal}
                aspectRatio={previewAspect}
                onAspectRatioChange={setPreviewAspect}
              />
            ) : (
              <div className="flex flex-1 flex-col items-center justify-center overflow-auto p-2">
                <SceneVisualEditor
                  layers={wallpaper.manifest.layers ?? []}
                  selectedId={selectedLayerId}
                  onSelect={onLayerSelect}
                  onTransformChange={onTransformChange}
                  onTransformCommit={onTransformCommit}
                  aspectRatio={previewAspect === "free" ? "16 / 9" : previewAspect}
                />
                <p className="mt-1.5 text-[10px] text-foreground-muted opacity-60">
                  Drag to move · corner handles to resize
                </p>
              </div>
            )}
          </div>
        </>
      ) : (
        <>
          {/* Non-scene: Editor / Preview tabs (video has Preview only) */}
          <div className="flex border-b border-border shrink-0">
            {(wallpaper.manifest.type === "video"
              ? (["preview"] as const)
              : (["code", "preview"] as const)
            ).map((tab) => (
              <button
                key={tab}
                onClick={() => setCenterTab(tab)}
                className={cn(
                  "px-3 py-1 text-xs transition-colors",
                  centerTab === tab
                    ? "border-b-2 border-accent text-accent"
                    : "text-foreground-muted hover:text-foreground"
                )}
              >
                {tab === "code" ? "Editor" : "Preview"}
              </button>
            ))}
          </div>
          <div className="flex flex-1 flex-col overflow-hidden">
            {centerTab === "preview" || wallpaper.manifest.type === "video" ? (
              <PreviewPanel
                wallpaper={wallpaper}
                isActive={isActive}
                restartSignal={previewRestartSignal}
                aspectRatio={previewAspect}
                onAspectRatioChange={setPreviewAspect}
              />
            ) : (
              <CodeEditor
                wallpaper={wallpaper}
                onSaved={onSaved}
              />
            )}
          </div>
        </>
      )}
    </div>
  );
}
