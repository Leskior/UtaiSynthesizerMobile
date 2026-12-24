import { describe, it, expect } from "vitest";
import { SEGMENT_DOCK_DIVIDER, dragSegmentDock, pullFullscreenDock, segmentDockHeight, workspaceLayout } from "./workspaceLayout";

describe("adaptive workspace", () => {
  it.each([[320, 640], [390, 844], [412, 915]])("uses compact controls and bottom navigation on portrait phone %ix%i", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "phone", compact: true, navigation: "bottom", trackWidth: 116 });
  });
  it.each([[640, 360], [844, 390], [960, 432], [1199, 499]])("uses compact controls and a navigation rail on short landscape %ix%i", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "phone", compact: true, navigation: "rail", trackWidth: 144 });
  });
  it.each([[600, 960], [768, 1024], [1024, 768], [1199, 800]])("uses the tablet split at %ix%i", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "tablet", compact: false, navigation: "rail" });
  });
  it("uses the wide layout only with enough width and height", () => {
    expect(workspaceLayout(1200, 500).size).toBe("wide");
    expect(workspaceLayout(1280, 432).size).toBe("phone");
    expect(workspaceLayout(599, 1024).compact).toBe(true);
  });
  it.each([220, 280, 390, 520, 670])("opens both panes by default with %ipx of height", height => {
    const dock = segmentDockHeight(height, 460, null);
    expect(dock.full).toBe(height - SEGMENT_DOCK_DIVIDER);
    expect(dock.height).toBeGreaterThanOrEqual(dock.full * .32);
    expect(dock.height).toBeLessThanOrEqual(dock.full * .70);
  });
  it("keeps a chosen free split proportion through rotation and uses old settings for defaults", () => {
    expect(segmentDockHeight(840, 460, null).height).toBe(460);
    expect(segmentDockHeight(0, 460, null)).toEqual({ full: 0, height: 0 });
    for (const share of [.05, .50, .95]) {
      const short = segmentDockHeight(260, 460, share);
      const tall = segmentDockHeight(840, 460, share);
      expect(short.height / short.full).toBeCloseTo(share);
      expect(tall.height / tall.full).toBeCloseTo(share);
    }
  });
});

describe("editor divider snap", () => {
  const { full } = segmentDockHeight(480, 250, null);

  it("allows every interior position and snaps only within 8px of either edge", () => {
    for (let y = 9; y < full - 8; y++) expect(dragSegmentDock(full, y, null)).toEqual({ edge: null, height: y });
    expect(dragSegmentDock(full, full - 8, null)).toEqual({ edge: "top", height: full });
    expect(dragSegmentDock(full, full + 200, null)).toEqual({ edge: "top", height: full });
    expect(dragSegmentDock(full, 8, null)).toEqual({ edge: "bottom", height: 0 });
    expect(dragSegmentDock(full, -200, null)).toEqual({ edge: "bottom", height: 0 });
  });

  it("releases each snapped edge after a 14px pull without jumping back mid-drag", () => {
    expect(dragSegmentDock(full, full - 14, "top")).toEqual({ edge: "top", height: full });
    expect(dragSegmentDock(full, full - 15, "top")).toEqual({ edge: null, height: full - 15 });
    expect(dragSegmentDock(full, 14, "bottom")).toEqual({ edge: "bottom", height: 0 });
    expect(dragSegmentDock(full, 15, "bottom")).toEqual({ edge: null, height: 15 });
    expect(dragSegmentDock(full, 5, "top")).toEqual({ edge: "bottom", height: 0 });
  });

  it("does not trigger before measurement or overlap snap zones on very short layouts", () => {
    expect(dragSegmentDock(0, 250, null)).toEqual({ edge: null, height: 0 });
    expect(dragSegmentDock(16, 8, "bottom")).toEqual({ edge: null, height: 8 });
    expect(dragSegmentDock(16, 0, "top")).toEqual({ edge: "bottom", height: 0 });
    expect(dragSegmentDock(16, 16, "bottom")).toEqual({ edge: "top", height: 16 });
  });

  it("pulls fullscreen directly to the ordinary ceiling, then continues as a normal drag", () => {
    expect(pullFullscreenDock(full, 12, 4, null, null)).toBeNull();
    expect(pullFullscreenDock(full, 12, 26, null, null)).toBeNull();
    expect(pullFullscreenDock(full, 12, 56, null, null)).toEqual({ releaseY: 56, position: { edge: "top", height: full } });
    expect(pullFullscreenDock(full, 12, 92, 56, "top")).toEqual({ releaseY: 56, position: { edge: null, height: full - 36 } });
    expect(pullFullscreenDock(full, 12, 18, 56, null)?.position).toEqual({ edge: "top", height: full });
    expect(pullFullscreenDock(full, 12, 700, 56, null)?.position).toEqual({ edge: "bottom", height: 0 });
  });
});
