export function scrollbarGeometry(totalWidth: number, viewWidth: number, trackWidth: number) {
  const maxScroll = Math.max(0, totalWidth - viewWidth);
  const thumbRatio = Math.max(0.05, Math.min(1, viewWidth / Math.max(1, totalWidth)));
  return { maxScroll, thumbRatio, travel: Math.max(0, trackWidth * (1 - thumbRatio)) };
}
export function clampScroll(value: number, max: number): number {
  return Math.round(Math.max(0, Math.min(max, value)));
}
export function scrollForDrag(startScroll: number, deltaX: number, maxScroll: number, travel: number): number {
  return travel > 0 ? clampScroll(startScroll + deltaX / travel * maxScroll, maxScroll) : 0;
}
