export type WorkspaceSize = "phone" | "tablet" | "wide";

/** CSS pixels, independent of physical screen density. Short landscape phones stay phones. */
export function workspaceLayout(width: number, height: number) {
  const size: WorkspaceSize = width < 600 || height < 500 ? "phone" : width < 1200 ? "tablet" : "wide";
  const portrait = height >= width;
  return {
    size, portrait,
    compact: size === "phone",
    navigation: size === "phone" && portrait ? "bottom" as const : "rail" as const,
    trackWidth: size === "phone" ? (portrait ? 116 : 144) : size === "tablet" ? 180 : 220,
  };
}

export const SEGMENT_DOCK_DIVIDER = 22;
export type SegmentDockEdge = "top" | "bottom" | null;
const DOCK_RELEASE_DISTANCE = 14;

/** Old installations have a px preference. Use it for the first sensible split, then store a
 * fraction after the user drags so the same split also fits after rotating or resizing. */
export function segmentDockHeight(height: number, legacyHeight: number, share: number | null) {
  const full = Math.max(0, height - SEGMENT_DOCK_DIVIDER);
  const preferred = Number.isFinite(legacyHeight) ? legacyHeight : 460;
  const initial = Math.max(full * .32, Math.min(full * .70, preferred));
  return { full, height: typeof share === "number" && share > 0 && share < 1 ? full * share : initial };
}

/** No interior stops. Capture only within 8 px of either edge; use a little hysteresis when
 * pulling away from an already-snapped edge. */
export function dragSegmentDock(full: number, requested: number, previous: SegmentDockEdge): { edge: SegmentDockEdge; height: number } {
  if (full <= 0) return { edge: null, height: 0 };
  const gap = (edge: SegmentDockEdge) => Math.min(previous === edge ? DOCK_RELEASE_DISTANCE : 8, full / 4);
  if (full - requested <= gap("top")) return { edge: "top", height: full };
  if (requested <= gap("bottom")) return { edge: "bottom", height: 0 };
  return { edge: null, height: requested };
}

/** Release the viewport edge with a small pull, then use a new origin at the normal ceiling.
 * Chrome has returned by then: don't subtract its height a second time from the finger delta. */
export function pullFullscreenDock(full: number, startY: number, currentY: number, releaseY: number | null, previous: SegmentDockEdge) {
  if (releaseY === null && currentY - startY <= DOCK_RELEASE_DISTANCE) return null;
  const origin = releaseY ?? currentY;
  return { releaseY: origin, position: dragSegmentDock(full, full - (currentY - origin), previous) };
}
