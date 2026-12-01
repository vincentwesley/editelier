import { describe, expect, it } from "vitest";
import { addPoint, canRemove, curveFn, fitPoints, GAP, isNeutralCurves, isNeutralWheels, MAX_POINTS, movePoint, seedPoints, shownPoints, wheelPuck, wheelRgb, wheelState, wheelValue, type Pt } from "../src/curves";

const luma = ([r, g, b]: number[]) => 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;

describe("wheels", () => {
  it("puck is luma-neutral, ring is equal RGB, and puck inverts", () => {
    expect(luma(wheelRgb(0.3, -0.2, 0))).toBeCloseTo(0, 6);
    expect(wheelRgb(0, 0, 0.2)).toEqual([0.2, 0.2, 0.2]);
    const [x, y, ring] = wheelPuck(wheelRgb(0.3, -0.2, 0.1));
    expect([x, y, ring].map((v) => +v.toFixed(6))).toEqual([0.3, -0.2, 0.1]);
  });

  it("stored values stay in the core's range and round-trip through the puck", () => {
    for (const v of wheelValue("lift", 5, 5, 9)) expect(Math.abs(v)).toBeLessThanOrEqual(1);
    for (const v of wheelValue("gain", -1, 0, -9)) expect(Math.abs(v)).toBeLessThanOrEqual(2);
    expect(wheelValue("lift", NaN, 0, NaN)).toEqual([0, 0, 0]);
    const s = wheelState("gamma", wheelValue("gamma", 0.6, -0.3, 0.1));
    expect([s.x, s.y, s.ring].map((v) => +v.toFixed(5))).toEqual([0.6, -0.3, 0.1]);
    expect(wheelState("lift", undefined)).toEqual({ x: 0, y: 0, ring: 0 });
  });

  it("neutral wheels: absent or all zero", () => {
    expect(isNeutralWheels()).toBe(true);
    expect(isNeutralWheels({ lift: [0, 0, 0] })).toBe(true);
    expect(isNeutralWheels({ gain: [0, 0.1, 0] })).toBe(false);
  });
});

describe("curves", () => {
  it("neutral curves evaluate to identity; seeds sit on it", () => {
    expect(curveFn("luma", [])(0.3)).toBe(0.3);
    expect(curveFn("hue_sat", [])(90)).toBe(1);
    for (const k of ["luma", "hue_hue", "hue_sat", "lum_sat"] as const) {
      const f = curveFn(k, seedPoints(k));
      expect(f(0.37 * (k.startsWith("hue") ? 360 : 1))).toBeCloseTo(k === "luma" ? 0.37 : k === "hue_hue" ? 0 : 1, 6);
    }
    expect(isNeutralCurves({ r: { points: [] } })).toBe(true);
    expect(isNeutralCurves({ r: { points: [[0, 0.1]] } })).toBe(false);
    expect(shownPoints("luma")).toEqual(seedPoints("luma"));
  });

  it("monotone: passes the points, holds the ends, never overshoots", () => {
    const pts: Pt[] = [[0, 0], [0.25, 0.1], [0.3, 0.8], [1, 0.85]];
    const f = curveFn("luma", pts);
    for (const [x, y] of pts) expect(f(x)).toBeCloseTo(y, 6);
    expect(f(-1)).toBe(0);
    expect(f(2)).toBe(0.85);
    let prev = -Infinity;
    for (let i = 0; i <= 1000; i++) {
      const y = f(i / 1000);
      expect(y).toBeGreaterThanOrEqual(prev - 1e-9);
      expect(y).toBeLessThanOrEqual(0.85 + 1e-9);
      prev = y;
    }
  });

  it("hue curves wrap; flat curves smoothstep", () => {
    const f = curveFn("hue_sat", [[30, 1.5], [200, 0.5]]);
    expect(f(10)).toBeCloseTo(f(370), 9);
    expect(f(359.999)).toBeCloseTo(f(0), 3);
    const flat = curveFn("hue_lum", [[0, 0], [100, 1]], true);
    expect(flat(50)).toBeCloseTo(0.5, 9);
    expect(flat(25)).toBeCloseTo(0.15625, 9);
  });

  it("fit: in range, sorted, spaced, at most 32", () => {
    expect(fitPoints("luma", [[0.5, 2], [-1, 0], [0.5004, 0.3]])).toEqual([[0, 0], [0.5, 1]]);
    expect(fitPoints("hue_hue", [[400, 999]])).toEqual([[360 * (1 - GAP), 180]]);
    expect(fitPoints("luma", Array.from({ length: 40 }, (_, i): Pt => [i / 40, 0.5])).length).toBe(MAX_POINTS);
  });

  it("add / move / remove keep points valid", () => {
    const seed = seedPoints("luma");
    const a = addPoint("luma", seed, 0.5, 0.7)!;
    expect(a).toEqual({ pts: [[0, 0], [0.5, 0.7], [1, 1]], i: 1 });
    expect(addPoint("luma", a.pts, 0.5, 0.2)).toBeNull();
    const m = movePoint("luma", a.pts, 1, 5, -3);
    expect(m[1]![0]).toBeCloseTo(1 - GAP, 9);
    expect(m[1]![1]).toBe(0);
    expect(fitPoints("luma", m)).toEqual(m);
    expect(movePoint("hue_sat", [[10, 1]], 0, 400, 1)[0]![0]).toBeLessThan(360);
    expect([canRemove("luma", 2), canRemove("luma", 3), canRemove("hue_hue", 1), canRemove("hue_hue", 2)]).toEqual([false, true, false, true]);
  });
});
