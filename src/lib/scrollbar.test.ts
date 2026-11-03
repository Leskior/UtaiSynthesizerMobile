import { expect, it } from "vitest";
import { scrollbarGeometry, scrollForDrag } from "./scrollbar";

it("maps thumb travel to the document, including minimum thumb width", () => {
  for (const total of [1000, 100000]) {
    const g = scrollbarGeometry(total, 100, 300);
    expect(scrollForDrag(0, g.travel, g.maxScroll, g.travel)).toBe(total - 100);
    expect(scrollForDrag(g.maxScroll, -g.travel, g.maxScroll, g.travel)).toBe(0);
    expect(scrollForDrag(0, g.travel * 2, g.maxScroll, g.travel)).toBe(total - 100);
  }
});
it("does not scroll hidden bars or short documents", () => {
  const g = scrollbarGeometry(50, 100, 300);
  expect(g.maxScroll).toBe(0); expect(g.thumbRatio).toBe(1);
  expect(scrollForDrag(0, 300, g.maxScroll, g.travel)).toBe(0);
  expect(scrollForDrag(10, 100, 900, 0)).toBe(0);
});
