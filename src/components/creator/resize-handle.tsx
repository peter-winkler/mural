import { useRef } from "react";

interface ResizeHandleProps {
  /** Called repeatedly during drag with the pixel delta (+right / -left). */
  onDelta: (delta: number) => void;
}

export function ResizeHandle({ onDelta }: ResizeHandleProps) {
  const dragging = useRef(false);
  const lastX = useRef(0);

  const onMouseDown = (e: React.MouseEvent) => {
    e.preventDefault();
    dragging.current = true;
    lastX.current = e.clientX;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";

    const onMove = (ev: MouseEvent) => {
      if (!dragging.current) return;
      const delta = ev.clientX - lastX.current;
      lastX.current = ev.clientX;
      if (delta !== 0) onDelta(delta);
    };
    const onUp = () => {
      dragging.current = false;
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  };

  return (
    <div
      className="group relative z-10 w-1 shrink-0 cursor-col-resize bg-border hover:bg-accent/60 active:bg-accent transition-colors"
      onMouseDown={onMouseDown}
    >
      {/* wider invisible hit area */}
      <div className="absolute inset-y-0 -inset-x-1" />
    </div>
  );
}
