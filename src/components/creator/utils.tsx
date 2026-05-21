import { FileCode, Globe, Film, Layers, Code2 } from "lucide-react";

export function wallpaperTypeIcon(type: string) {
  switch (type) {
    case "shader": return <FileCode className="size-4 shrink-0 text-accent" />;
    case "web":    return <Globe className="size-4 shrink-0 text-accent" />;
    case "video":  return <Film className="size-4 shrink-0 text-accent" />;
    case "scene":  return <Layers className="size-4 shrink-0 text-accent" />;
    default:       return <Code2 className="size-4 shrink-0 text-foreground-muted" />;
  }
}
