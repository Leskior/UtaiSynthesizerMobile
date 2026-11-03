import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";

/** One captured pointer per gesture; close transactions even on cancellation,
 * app switching, or unmount. Callbacks stay current across controlled updates. */
export function usePointerDrag<T extends HTMLElement>(options: {
  start: (e: ReactPointerEvent<T>) => boolean | void;
  move: (e: PointerEvent) => void;
  end?: () => void;
}) {
  const current = useRef(options);
  current.current = options;
  const active = useRef<{ id: number; element: T } | null>(null);
  const finish = () => {
    const drag = active.current;
    if (!drag) return;
    active.current = null;
    if (drag.element.hasPointerCapture(drag.id)) drag.element.releasePointerCapture(drag.id);
    current.current.end?.();
  };
  useEffect(() => {
    const move = (e: PointerEvent) => {
      if (active.current?.id !== e.pointerId) return;
      e.preventDefault();
      current.current.move(e);
    };
    const end = (e: PointerEvent) => { if (active.current?.id === e.pointerId) finish(); };
    const hidden = () => { if (document.hidden) finish(); };
    document.addEventListener("pointermove", move, { passive: false });
    document.addEventListener("pointerup", end);
    document.addEventListener("pointercancel", end);
    document.addEventListener("lostpointercapture", end);
    window.addEventListener("blur", finish);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      finish();
      document.removeEventListener("pointermove", move);
      document.removeEventListener("pointerup", end);
      document.removeEventListener("pointercancel", end);
      document.removeEventListener("lostpointercapture", end);
      window.removeEventListener("blur", finish);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);
  return (e: ReactPointerEvent<T>) => {
    if (!e.isPrimary || e.button !== 0 || active.current) return;
    if (current.current.start(e) === false) return;
    active.current = { id: e.pointerId, element: e.currentTarget };
    e.currentTarget.setPointerCapture(e.pointerId);
    e.preventDefault();
    e.stopPropagation();
  };
}
