import { describe, expect, it } from "vitest";
import type { Rect } from "../src/api/types";
import { cropFromPercent, dragCrop, fitAspect, FULL, isIdentity, MIN_SIDE, NO_FRAMING, panoramaRegion, panParams, panRect, shownRect } from "../src/framing";

const close = (a: Rect, b: Rect) => a.forEach((v, i) => expect(v).toBeCloseTo(b[i]!, 6));
const inside = (r: Rect) => {
  expect(r[0]).toBeGreaterThanOrEqual(-1e-9);
  expect(r[1]).toBeGreaterThanOrEqual(-1e-9);
  expect(r[0] + r[2]).toBeLessThanOrEqual(1 + 1e-9);
  expect(r[1] + r[3]).toBeLessThanOrEqual(1 + 1e-9);
  expect(Math.min(r[2], r[3])).toBeGreaterThanOrEqual(MIN_SIDE - 1e-9);
};
const s43 = { w: 400, h: 300 };

describe("crop framing maths (mirrors core framing.rs)", () => {
  it("aspect presets take the largest centred rect, in pixels", () => {
    // Same cases as the core's aspect_presets_take_the_largest_centred_rect.
    close(fitAspect(FULL, 1, s43), [50 / 400, 0, 300 / 400, 1]);
    close(fitAspect(FULL, 4 / 5, s43), [80 / 400, 0, 240 / 400, 1]);
    close(fitAspect(FULL, 9 / 16, { w: 1920, h: 1080 }), [(1920 - 607.5) / 2 / 1920, 0, 607.5 / 1920, 1]);
    close(fitAspect(FULL, 16 / 9, { w: 1000, h: 1000 }), [0, (1 - 0.5625) / 2, 1, 0.5625]);
    close(fitAspect([0.1, 0.2, 0.5, 0.5], null, s43), [0.1, 0.2, 0.5, 0.5]);
  });

  it("straighten shrinks the shown window about its centre, keeping its shape", () => {
    const f = { crop: [...FULL] as Rect, aspect: "free" as const, angle: 10 };
    const r = shownRect(f, s43);
    expect(r[0] + r[2] / 2).toBeCloseTo(0.5, 9);
    expect(r[1] + r[3] / 2).toBeCloseTo(0.5, 9);
    expect(r[2]).toBeLessThan(1);
    expect((r[2] * 400) / (r[3] * 300)).toBeCloseTo(4 / 3, 9);
    close(shownRect({ ...f, angle: 0 }, s43), FULL);
  });

  it("free drags move one edge and stay inside the picture", () => {
    close(dragCrop(FULL, "se", -0.25, -0.5, null, s43), [0, 0, 0.75, 0.5]);
    close(dragCrop(FULL, "w", 0.3, 0, null, s43), [0.3, 0, 0.7, 1]);
    const r = dragCrop([0.2, 0.2, 0.5, 0.5], "nw", -1, -1, null, s43);
    close(r, [0, 0, 0.7, 0.7]);
    inside(dragCrop([0.2, 0.2, 0.5, 0.5], "e", 5, 0, null, s43));
    expect(dragCrop([0.2, 0.2, 0.5, 0.5], "e", -5, 0, null, s43)[2]).toBeCloseTo(MIN_SIDE, 9);
  });

  it("moving keeps the size and clamps to the edges", () => {
    close(dragCrop([0.2, 0.2, 0.5, 0.5], "move", 0.1, -0.1, null, s43), [0.3, 0.1, 0.5, 0.5]);
    close(dragCrop([0.2, 0.2, 0.5, 0.5], "move", 9, 9, null, s43), [0.5, 0.5, 0.5, 0.5]);
  });

  it("drags with a shape keep its pixel aspect and stay inside", () => {
    const start = fitAspect(FULL, 4 / 5, s43);
    for (const h of ["nw", "n", "ne", "e", "se", "s", "sw", "w"] as const)
      for (const [dx, dy] of [[0.2, 0.1], [-0.3, -0.4], [2, 2], [-2, -2]]) {
        const r = dragCrop(start, h, dx!, dy!, 4 / 5, s43);
        inside(r);
        expect((r[2] * 400) / (r[3] * 300)).toBeCloseTo(4 / 5, 6);
      }
    // A corner drag anchors the opposite corner.
    const r = dragCrop(start, "se", -0.1, 0, 4 / 5, s43);
    expect(r[0]).toBeCloseTo(start[0], 9);
    expect(r[1]).toBeCloseTo(start[1], 9);
  });

  it("typed percentages are clamped into a valid crop", () => {
    close(cropFromPercent(10, 20, 50, 50), [0.1, 0.2, 0.5, 0.5]);
    close(cropFromPercent(90, 90, 50, 50), [0.5, 0.5, 0.5, 0.5]);
    inside(cropFromPercent(-5, Number.NaN, 0, 500));
  });

  it("pan/zoom windows round-trip through zoom and position", () => {
    close(panRect(1, 0.7, -0.3), FULL);
    close(panRect(2, -1, 1), [0, 0.5, 0.5, 0.5]);
    for (const [z, x, y] of [[1.5, 0, 0], [2, -0.5, 0.8], [3, 1, -1]] as const) {
      const r = panRect(z, x, y);
      inside(r);
      const back = panParams(r);
      expect(back.zoom).toBeCloseTo(z, 9);
      expect(back.px).toBeCloseTo(x, 9);
      expect(back.py).toBeCloseTo(y, 9);
    }
  });

  it("panorama region matches the Rust split (largest centred 4n:5 rect)", () => {
    close(panoramaRegion({ w: 4000, h: 1000 }, 3), [800 / 4000, 0, 2400 / 4000, 1]);
    close(panoramaRegion({ w: 1000, h: 1000 }, 1), [0.1, 0, 0.8, 1]);
  });

  it("identity framing is recognised", () => {
    expect(isIdentity(NO_FRAMING)).toBe(true);
    expect(isIdentity(undefined)).toBe(true);
    expect(isIdentity({ ...NO_FRAMING, angle: 1 })).toBe(false);
    expect(isIdentity({ ...NO_FRAMING, aspect: "4:5" })).toBe(false);
  });
});
