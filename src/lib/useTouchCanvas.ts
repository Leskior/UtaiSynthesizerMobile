import { useEffect, useRef, type RefObject } from "react";

type Point = { x: number; y: number };
interface TouchCanvasOptions {
  shouldHandle?: (clientX: number, clientY: number) => boolean;
  allPointers?: boolean;
  mode: "browse" | "mouse";
  pan: (dx: number, dy: number) => void;
  zoom: (factor: number, clientX: number, clientY: number) => void;
  tap?: (x: number, y: number) => void;
  doubleTap?: (x: number, y: number) => void;
  doubleTapInMouseMode?: boolean;
  hold?: (x: number, y: number) => void;
}

/** Touch browsing is separate from editing, so a scroll never accidentally moves a clip/note. */
export function useTouchCanvas(ref: RefObject<HTMLCanvasElement | null>, options: TouchCanvasOptions, enabled = true) {
  const current = useRef(options);
  current.current = options;
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas || !enabled) return;
    const previousTouchAction = canvas.style.touchAction;
    canvas.style.touchAction = "none";
    const points = new Map<number, Point>();
    let start: Point | null = null;
    let moved = false, multi = false, began = 0, distance = 0, editing = false;
    let holdTimer = 0, held = false;
    let clickPointer: number | null = null;
    const clearHold = () => { window.clearTimeout(holdTimer); holdTimer = 0; };
    const fireHold = () => {
      if (!start || moved || multi || editing || held) return;
      held = true; lastTap = null; clearHold();
      current.current.hold?.(start.x, start.y);
    };
    let lastTap: (Point & { at: number }) | null = null;
    const mouse = (type: string, p: Point) => (type === "mousedown" ? canvas : document).dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: p.x, clientY: p.y, button: 0, buttons: type === "mouseup" ? 0 : 1 }));
    const swallow = (e: PointerEvent) => { e.preventDefault(); e.stopImmediatePropagation(); };
    const down = (e: PointerEvent) => {
      if (e.pointerType !== "touch" && !current.current.allPointers) return;
      if (current.current.shouldHandle?.(e.clientX, e.clientY) === false) return;
      swallow(e);
      clickPointer = e.pointerId;
      const p = { x: e.clientX, y: e.clientY };
      points.set(e.pointerId, p);
      canvas.setPointerCapture(e.pointerId);
      if (points.size === 1) {
        start = p; moved = false; multi = false; held = false; began = performance.now();
        editing = current.current.mode === "mouse";
        if (editing) mouse("mousedown", p);
        else { clearHold(); holdTimer = window.setTimeout(fireHold, 550); }
      } else {
        multi = true; moved = true; lastTap = null; clearHold();
        if (editing) { mouse("mouseup", p); editing = false; }
        const [a, b] = [...points.values()];
        distance = Math.hypot(a!.x - b!.x, a!.y - b!.y);
      }
    };
    const move = (e: PointerEvent) => {
      const previous = points.get(e.pointerId);
      if (!previous) return;
      swallow(e);
      const p = { x: e.clientX, y: e.clientY };
      points.set(e.pointerId, p);
      if (start && Math.hypot(p.x - start.x, p.y - start.y) > 6) { moved = true; lastTap = null; clearHold(); }
      if (editing) { mouse("mousemove", p); return; }
      if (points.size === 1) {
        if (moved) current.current.pan(previous.x - p.x, previous.y - p.y);
      } else {
        const [a, b] = [...points.values()];
        const next = Math.hypot(a!.x - b!.x, a!.y - b!.y);
        if (distance > 10 && next > 10) current.current.zoom(next / distance, (a!.x + b!.x) / 2, (a!.y + b!.y) / 2);
        distance = next;
      }
    };
    const up = (e: PointerEvent) => {
      if (!points.has(e.pointerId)) return;
      swallow(e);
      const p = { x: e.clientX, y: e.clientY };
      clearHold();
      points.delete(e.pointerId);
      const wasEditing = editing;
      if (wasEditing) { mouse("mouseup", p); editing = false; }
      if (e.type !== "pointerup") lastTap = null;
      if ((!wasEditing || current.current.doubleTapInMouseMode) && !moved && !multi && !held && e.type === "pointerup" && start) {
        const now = performance.now();
        if (now - began > 550) {
          if (!wasEditing) current.current.hold?.(p.x, p.y);
          lastTap = null;
        }
        else if (lastTap && now - lastTap.at < 330 && Math.hypot(p.x - lastTap.x, p.y - lastTap.y) < 28) {
          current.current.doubleTap?.(p.x, p.y); lastTap = null;
        } else {
          if (!wasEditing) current.current.tap?.(p.x, p.y);
          lastTap = { ...p, at: now };
        }
      }
      if (canvas.hasPointerCapture(e.pointerId)) canvas.releasePointerCapture(e.pointerId);
      if (!points.size) { start = null; distance = 0; }
    };
    const cancel = () => {
      clearHold();
      if (editing && start) mouse("mouseup", start);
      editing = false; points.clear(); start = null; distance = 0; lastTap = null;
    };
    const hidden = () => { if (document.hidden) cancel(); };
    const context = (e: Event) => {
      // Android can emit its native long-press menu before pointerup. The hook
      // owns that gesture and dispatches exactly one application hold action.
      if (e.isTrusted && points.size) { e.preventDefault(); e.stopImmediatePropagation(); fireHold(); }
    };
    const click = (e: MouseEvent) => {
      // Click is a separate PointerEvent in Chromium: preventDefault(pointerdown)
      // suppresses compat mouse events but DOES NOT suppress this release click.
      // A long hold may have opened a sheet underneath the finger in the meantime.
      if ((e as PointerEvent).pointerId === clickPointer) {
        e.preventDefault(); e.stopImmediatePropagation(); clickPointer = null;
      }
    };
    document.addEventListener("click", click, true);
    canvas.addEventListener("contextmenu", context, true);
    canvas.addEventListener("lostpointercapture", up, true);
    window.addEventListener("blur", cancel);
    document.addEventListener("visibilitychange", hidden);
    canvas.addEventListener("pointerdown", down, true);
    canvas.addEventListener("pointermove", move, true);
    canvas.addEventListener("pointerup", up, true);
    canvas.addEventListener("pointercancel", up, true);
    return () => {
      clearHold();
      canvas.style.touchAction = previousTouchAction;
      document.removeEventListener("click", click, true);
      canvas.removeEventListener("contextmenu", context, true);
      canvas.removeEventListener("lostpointercapture", up, true);
      window.removeEventListener("blur", cancel);
      document.removeEventListener("visibilitychange", hidden);
      if (editing && start) mouse("mouseup", start);
      canvas.removeEventListener("pointerdown", down, true);
      canvas.removeEventListener("pointermove", move, true);
      canvas.removeEventListener("pointerup", up, true);
      canvas.removeEventListener("pointercancel", up, true);
    };
  }, [ref, enabled]);
}

export function canvasMouse(canvas: HTMLCanvasElement | null, type: string, x: number, y: number) {
  canvas?.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons: type === "mousedown" ? 1 : 0 }));
}
