import { describe, it, expect } from "vitest";
import { workspaceLayout } from "./workspaceLayout";

describe("adaptive workspace", () => {
  it.each([[320, 640], [390, 844], [412, 915]])("keeps portrait phone %ix%i in a single pane with bottom navigation", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "phone", singlePane: true, navigation: "bottom", trackWidth: 116 });
  });
  it.each([[640, 360], [844, 390], [960, 432], [1199, 499]])("keeps short landscape %ix%i usable without a split editor", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "phone", singlePane: true, navigation: "rail", trackWidth: 144 });
  });
  it.each([[600, 960], [768, 1024], [1024, 768], [1199, 800]])("uses the tablet split at %ix%i", (w, h) => {
    expect(workspaceLayout(w, h)).toMatchObject({ size: "tablet", singlePane: false, navigation: "rail" });
  });
  it("uses the wide layout only with enough width and height", () => {
    expect(workspaceLayout(1200, 500).size).toBe("wide");
    expect(workspaceLayout(1280, 432).size).toBe("phone");
    expect(workspaceLayout(599, 1024).singlePane).toBe(true);
  });
});
