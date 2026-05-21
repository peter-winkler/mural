import { Film, ImageIcon, Type } from "lucide-react";
import { type CreatorWallpaper, type LayerDef } from "@/types/tauri";
import { CodeEditor } from "./code-editor";

interface SceneLayerEditorProps {
  wallpaper: CreatorWallpaper;
  layer: LayerDef;
  onSaved?: () => void;
}

/** Center panel content when a specific scene layer is selected. */
export function SceneLayerEditor({ wallpaper, layer, onSaved }: SceneLayerEditorProps) {
  switch (layer.type) {
    case "shader":
      return (
        <CodeEditor
          wallpaper={wallpaper}
          filename={layer.src}
          onSaved={onSaved}
        />
      );

    case "video":
    case "image": {
      const Icon = layer.type === "video" ? Film : ImageIcon;
      return (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <Icon className="size-10 text-foreground-muted/30" />
          <p className="text-xs text-foreground-muted">
            Select a file in the{" "}
            <span className="text-accent">Properties</span> tab →
          </p>
        </div>
      );
    }

    case "color":
      return (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <div
            className="size-12 rounded-lg border border-border shadow-sm"
            style={{ background: layer.color ?? "#000" }}
          />
          <p className="text-xs text-foreground-muted">
            Configure color and blend mode in the{" "}
            <span className="text-accent">Layer</span> tab →
          </p>
        </div>
      );

    case "text":
      return (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center">
          <Type className="size-10 text-foreground-muted/30" />
          <div>
            <p className="text-sm font-medium text-foreground-secondary">Text Layer</p>
            <p className="mt-1 text-xs text-foreground-muted">
              {layer.text_config?.content ?? "Hello World"}
            </p>
          </div>
          <p className="text-xs text-foreground-muted">
            Configure text content and style in the{" "}
            <span className="text-accent">Layer</span> tab →
          </p>
        </div>
      );
  }
}
