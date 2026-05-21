import { useState, useEffect, useCallback, useRef } from "react";
import MonacoEditor from "@monaco-editor/react";
import type { editor } from "monaco-editor";
import { Button } from "@/components/ui/button";
import { Save, RotateCcw, Film } from "lucide-react";
import { cn } from "@/lib/utils";
import { type CreatorWallpaper, readCreatorFile, writeCreatorFile } from "@/types/tauri";
import { toast } from "sonner";

// ── Language detection ─────────────────────────────────────────────────────

function languageForEntry(entry: string): string {
  if (entry.endsWith(".glsl") || entry.endsWith(".frag") || entry.endsWith(".vert")) {
    return "glsl";
  }
  if (entry.endsWith(".html") || entry.endsWith(".htm")) {
    return "html";
  }
  if (entry.endsWith(".js") || entry.endsWith(".mjs")) {
    return "javascript";
  }
  if (entry.endsWith(".ts")) {
    return "typescript";
  }
  if (entry.endsWith(".css")) {
    return "css";
  }
  return "plaintext";
}

// GLSL is not built-in to Monaco — register it once
let glslRegistered = false;
function ensureGlslLanguage(monaco: typeof import("monaco-editor")) {
  if (glslRegistered) return;
  glslRegistered = true;
  monaco.languages.register({ id: "glsl" });
  monaco.languages.setMonarchTokensProvider("glsl", {
    keywords: [
      "void", "bool", "int", "uint", "float", "vec2", "vec3", "vec4",
      "bvec2", "bvec3", "bvec4", "ivec2", "ivec3", "ivec4",
      "uvec2", "uvec3", "uvec4", "mat2", "mat3", "mat4",
      "sampler2D", "samplerCube", "uniform", "varying", "attribute",
      "in", "out", "inout", "const", "precision",
      "mediump", "highp", "lowp",
      "if", "else", "for", "while", "do", "break", "continue", "return",
      "discard", "struct",
    ],
    builtins: [
      "gl_FragCoord", "gl_FragColor", "gl_Position", "gl_PointSize",
      "sin", "cos", "tan", "asin", "acos", "atan", "pow", "exp", "log",
      "sqrt", "abs", "sign", "floor", "ceil", "fract", "mod", "min", "max",
      "clamp", "mix", "step", "smoothstep", "length", "distance", "dot",
      "cross", "normalize", "reflect", "refract", "texture2D", "textureCube",
    ],
    tokenizer: {
      root: [
        [/\/\/.*$/, "comment"],
        [/\/\*/, "comment", "@comment"],
        [/#\w+/, "keyword.directive"],
        [/\b(void|bool|int|uint|float|vec[234]|bvec[234]|ivec[234]|uvec[234]|mat[234]|sampler2D|samplerCube)\b/, "type"],
        [/\b(uniform|varying|attribute|in|out|inout|const|precision|mediump|highp|lowp)\b/, "keyword"],
        [/\b(if|else|for|while|do|break|continue|return|discard|struct)\b/, "keyword.control"],
        [/\b(gl_FragCoord|gl_FragColor|gl_Position|gl_PointSize)\b/, "variable.language"],
        [/[0-9]+\.[0-9]*(e[+-]?[0-9]+)?[fF]?/, "number.float"],
        [/[0-9]+[uU]?/, "number"],
        [/[{}[\]();,.]/, "delimiter"],
        [/[+\-*/=<>!&|^~%]/, "operator"],
        [/[a-zA-Z_]\w*/, {
          cases: {
            "@builtins": "support.function",
            "@default": "identifier",
          },
        }],
      ],
      comment: [
        [/[^/*]+/, "comment"],
        [/\*\//, "comment", "@pop"],
        [/[/*]/, "comment"],
      ],
    },
  } as Parameters<typeof monaco.languages.setMonarchTokensProvider>[1]);
}

// ── CodeEditor ─────────────────────────────────────────────────────────────

interface CodeEditorProps {
  wallpaper: CreatorWallpaper;
  /** Override the file to load. Defaults to `wallpaper.manifest.entry`. */
  filename?: string;
  onSaved?: () => void;
}

export function CodeEditor({ wallpaper, filename: filenameProp, onSaved }: CodeEditorProps) {
  const [content, setContent] = useState<string>("");
  const [savedContent, setSavedContent] = useState<string>("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const editorRef = useRef<editor.IStandaloneCodeEditor | null>(null);

  const filename = filenameProp ?? wallpaper.manifest.entry;
  const language = languageForEntry(filename);
  const isDirty = content !== savedContent;

  // Load file content when wallpaper changes
  useEffect(() => {
    setLoading(true);
    setContent("");
    setSavedContent("");
    readCreatorFile(wallpaper.path, filename)
      .then((text) => {
        setContent(text);
        setSavedContent(text);
      })
      .catch((err) => toast.error(`Failed to load file: ${err}`))
      .finally(() => setLoading(false));
  }, [wallpaper.path, filename]);

  const handleSave = useCallback(async () => {
    if (!isDirty || saving) return;
    setSaving(true);
    try {
      await writeCreatorFile(wallpaper.path, filename, content);
      setSavedContent(content);
      toast.success("Saved");
      onSaved?.();
    } catch (err) {
      toast.error(`Save failed: ${err}`);
    } finally {
      setSaving(false);
    }
  }, [wallpaper.path, filename, content, isDirty, saving, onSaved]);

  const handleRevert = useCallback(() => {
    setContent(savedContent);
    editorRef.current?.setValue(savedContent);
  }, [savedContent]);

  // Ctrl+S to save; apply custom theme
  const handleEditorMount = (editorInstance: editor.IStandaloneCodeEditor, monaco: typeof import("monaco-editor")) => {
    editorRef.current = editorInstance;
    ensureGlslLanguage(monaco);

    monaco.editor.defineTheme("mural-dark", {
      base: "vs-dark",
      inherit: true,
      rules: [
        { token: "comment",           foreground: "6c7086", fontStyle: "italic" },
        { token: "keyword",           foreground: "cba6f7" },
        { token: "keyword.control",   foreground: "cba6f7" },
        { token: "keyword.directive", foreground: "cba6f7" },
        { token: "type",              foreground: "89b4fa" },
        { token: "string",            foreground: "a6e3a1" },
        { token: "number",            foreground: "fab387" },
        { token: "number.float",      foreground: "fab387" },
        { token: "variable.language", foreground: "f38ba8" },
        { token: "support.function",  foreground: "89dceb" },
        { token: "operator",          foreground: "cdd6f4" },
        { token: "delimiter",         foreground: "cdd6f4" },
      ],
      colors: {
        "editor.background":                   "#1e1e2e",
        "editor.foreground":                   "#cdd6f4",
        "editorLineNumber.foreground":         "#45475a",
        "editorLineNumber.activeForeground":   "#cdd6f4",
        "editor.lineHighlightBackground":      "#313244",
        "editor.selectionBackground":          "#45475a",
        "editorCursor.foreground":             "#cba6f7",
        "editor.inactiveSelectionBackground":  "#313244",
      },
    });
    monaco.editor.setTheme("mural-dark");

    editorInstance.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
      handleSave();
    });
  };

  // Video wallpapers aren't text-editable — show a file drop info panel instead
  if (wallpaper.manifest.type === "video") {
    return (
      <div className="flex h-full flex-col">
        <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5">
          <span className="text-xs text-foreground-muted font-mono flex-1 truncate">
            {wallpaper.manifest.title}
            {" / "}
            <span className="text-foreground-secondary">{wallpaper.manifest.entry}</span>
          </span>
        </div>
        <div className="flex flex-1 flex-col items-center justify-center gap-4 p-6 text-center">
          <Film className="size-12 text-foreground-muted/30" />
          <div>
            <p className="text-sm font-medium text-foreground-secondary">Video Wallpaper</p>
            <p className="text-xs text-foreground-muted mt-1">
              Copy your MP4 file into the wallpaper directory:
            </p>
            <p className="mt-2 rounded bg-surface-hover px-3 py-1.5 font-mono text-xs text-foreground break-all">
              {wallpaper.path}/{wallpaper.manifest.entry}
            </p>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      {/* Toolbar */}
      <div className="flex items-center gap-2 border-b border-border bg-surface px-3 py-1.5">
        <span className="text-xs text-foreground-muted font-mono flex-1 truncate">
          {wallpaper.manifest.title}
          {" / "}
          <span className={cn(isDirty ? "text-warning" : "text-foreground-secondary")}>
            {filename}
            {isDirty ? " ●" : ""}
          </span>
        </span>
        <Button
          variant="ghost"
          size="sm"
          onClick={handleRevert}
          disabled={!isDirty || saving}
          className="h-7 px-2 text-xs"
        >
          <RotateCcw className="mr-1 size-3" />
          Revert
        </Button>
        <Button
          size="sm"
          onClick={handleSave}
          disabled={!isDirty || saving}
          className="h-7 px-2 text-xs"
        >
          <Save className="mr-1 size-3" />
          {saving ? "Saving…" : "Save"}
        </Button>
      </div>

      {/* Editor */}
      <div className="flex-1 overflow-hidden">
        {loading ? (
          <div className="flex h-full items-center justify-center">
            <div className="size-6 animate-spin rounded-full border-2 border-border border-t-accent" />
          </div>
        ) : (
          <MonacoEditor
            height="100%"
            language={language}
            value={content}
            theme="vs-dark"
            onChange={(value) => setContent(value ?? "")}
            onMount={handleEditorMount}
            options={{
              minimap: { enabled: false },
              fontSize: 13,
              lineHeight: 20,
              fontFamily: "'JetBrains Mono', 'Fira Code', 'Cascadia Code', monospace",
              fontLigatures: true,
              scrollBeyondLastLine: false,
              automaticLayout: true,
              tabSize: 2,
              insertSpaces: true,
              wordWrap: "off",
              renderLineHighlight: "line",
              smoothScrolling: true,
              cursorBlinking: "smooth",
              padding: { top: 8, bottom: 8 },
            }}
          />
        )}
      </div>
    </div>
  );
}
