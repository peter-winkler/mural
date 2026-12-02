import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Hover state that cannot get stuck. mouseleave never fires when a menu or
 * dialog opens over the element, which left cards "hovered" (and their live
 * previews running) after the menu closed. While hovered, any pointer
 * movement outside the element clears it.
 */
export function useHover<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [hovered, setHovered] = useState(false);

  useEffect(() => {
    if (!hovered) return;
    const check = (e: PointerEvent) => {
      const el = ref.current;
      if (!el || !(e.target instanceof Node) || !el.contains(e.target)) setHovered(false);
    };
    const leave = () => setHovered(false);
    document.addEventListener("pointermove", check, true);
    window.addEventListener("blur", leave);
    return () => {
      document.removeEventListener("pointermove", check, true);
      window.removeEventListener("blur", leave);
    };
  }, [hovered]);

  const onMouseEnter = useCallback(() => setHovered(true), []);
  const onMouseLeave = useCallback(() => setHovered(false), []);
  return { ref, hovered, bind: { ref, onMouseEnter, onMouseLeave } };
}
