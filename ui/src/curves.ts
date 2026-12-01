// Advanced grade maths without the DOM (D28): colour-wheel pucks and the curve editor's points.
// Mirrors crates/editelier-core (grade.rs wheel_rgb / Wheels::check, curve.rs Curve::check / eval) so the
// UI draws what the renderer does and never sends a value the core would refuse.
import type { Curve, Curves, Rgb, Wheels } from "./api/types";

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, Number.isFinite(v) ? v : 0));

// ---- wheels ----
export type WheelKey = keyof Wheels;
/** Each wheel channel is -max..max (core `Wheels::check`). */
export const WHEEL_MAX: Record<WheelKey, number> = { lift: 1, gamma: 1, gain: 2, offset: 1, shadow: 1, mid: 1, high: 1 };
/** Puck at the rim = this share of the wheel's range (the full range is far too strong to steer by hand). */
export const PUCK_THROW = 0.25;

// Rec.709 luma weights, as the core.
const KR = 0.2126;
const KB = 0.0722;
const KG = 1 - KR - KB;

/** Core `wheel_rgb`: puck (x along Cb, y along Cr) as a zero-luma RGB delta, plus the ring as equal RGB. */
export function wheelRgb(x: number, y: number, ring: number): Rgb {
  const r = 2 * (1 - KR) * y;
  const b = 2 * (1 - KB) * x;
  const g = -(KR * r + KB * b) / KG;
  return [r + ring, g + ring, b + ring];
}

/** Core `wheel_puck`: inverse of `wheelRgb`. */
export function wheelPuck([r, g, b]: Rgb): [number, number, number] {
  const ring = KR * r + KG * g + KB * b;
  return [(b - ring) / (2 * (1 - KB)), (r - ring) / (2 * (1 - KR)), ring];
}

/** The stored value for a puck in the unit disc (pulled back onto it) and a ring amount, clamped to the core's range. */
export function wheelValue(key: WheelKey, x: number, y: number, ring: number): Rgb {
  const max = WHEEL_MAX[key];
  const [px, py] = inDisc(x, y);
  const s = max * PUCK_THROW;
  return wheelRgb(px * s, py * s, clamp(ring, -max, max)).map((v) => clamp(v, -max, max)) as Rgb;
}

/** Puck (unit disc) and ring for a stored wheel; absent = centre. */
export function wheelState(key: WheelKey, rgb: Rgb | undefined): { x: number; y: number; ring: number } {
  const [x, y, ring] = wheelPuck(rgb ?? [0, 0, 0]);
  const s = WHEEL_MAX[key] * PUCK_THROW;
  const [px, py] = inDisc(x / s, y / s);
  return { x: px, y: py, ring };
}

export function inDisc(x: number, y: number): [number, number] {
  const d = Math.hypot(x, y);
  return d > 1 ? [x / d, y / d] : [x, y];
}

export const isNeutralWheels = (w?: Wheels) => !w || Object.values(w).every((v?: Rgb) => !v || v.every((c) => c === 0));

// ---- curves ----
export type CurveKey = keyof Curves;
export interface Kind {
  /** Domain length: 360 degrees for hue, 1 otherwise. */
  span: number;
  lo: number;
  hi: number;
  periodic: boolean;
  /** The value that changes nothing. */
  id: (x: number) => number;
}
const TONE: Kind = { span: 1, lo: 0, hi: 1, periodic: false, id: (x) => x };
export const KINDS: Record<CurveKey, Kind> = {
  r: TONE,
  g: TONE,
  b: TONE,
  luma: TONE,
  hue_hue: { span: 360, lo: -180, hi: 180, periodic: true, id: () => 0 },
  hue_sat: { span: 360, lo: 0, hi: 2, periodic: true, id: () => 1 },
  hue_lum: { span: 360, lo: -1, hi: 1, periodic: true, id: () => 0 },
  lum_sat: { span: 1, lo: 0, hi: 2, periodic: false, id: () => 1 },
};
/** Core `MAX_POINTS`. */
export const MAX_POINTS = 32;
/** Smallest x gap the core accepts, as a share of the domain (a hair more so f32 rounding can't trip it). */
export const GAP = 1.01e-3;

export type Pt = [number, number];

export const isNeutralCurves = (c?: Curves) => !c || Object.values(c).every((v) => !v?.points?.length);

/** Points the editor shows for a neutral curve: the ends of the identity line, or six hue anchors. */
export function seedPoints(key: CurveKey): Pt[] {
  const k = KINDS[key];
  if (k.periodic) return [0, 60, 120, 180, 240, 300].map((x) => [x, k.id(x)]);
  return [
    [0, k.id(0)],
    [1, k.id(1)],
  ];
}

/** Points to edit: the curve's own, or the seed. */
export const shownPoints = (key: CurveKey, c?: Curve): Pt[] => (c?.points?.length ? c.points.map(([x, y]) => [x, y] as Pt) : seedPoints(key));

/** Points the core accepts (`Curve::check`): in range, sorted, spaced, at most 32. */
export function fitPoints(key: CurveKey, pts: Pt[]): Pt[] {
  const k = KINDS[key];
  const xMax = k.periodic ? k.span * (1 - GAP) : k.span;
  const sorted = pts.map(([x, y]): Pt => [clamp(x, 0, xMax), clamp(y, k.lo, k.hi)]).sort((a, b) => a[0] - b[0]);
  const out: Pt[] = [];
  for (const p of sorted) if (!out.length || p[0] - out[out.length - 1]![0] >= k.span * 1e-3) out.push(p);
  return out.slice(0, MAX_POINTS);
}

/** Point `i` moved to (x, y), kept between its neighbours and inside the range. */
export function movePoint(key: CurveKey, pts: Pt[], i: number, x: number, y: number): Pt[] {
  const k = KINDS[key];
  const g = k.span * GAP;
  const lo = i > 0 ? pts[i - 1]![0] + g : 0;
  const hi = i < pts.length - 1 ? pts[i + 1]![0] - g : k.periodic ? k.span - g : k.span;
  const out = pts.slice();
  out[i] = [clamp(x, lo, Math.max(lo, hi)), clamp(y, k.lo, k.hi)];
  return out;
}

/** Adds a point at (x, y); returns the points and its index, or null when full or too close to another. */
export function addPoint(key: CurveKey, pts: Pt[], x: number, y: number): { pts: Pt[]; i: number } | null {
  const k = KINDS[key];
  if (pts.length >= MAX_POINTS) return null;
  const xMax = k.periodic ? k.span * (1 - GAP) : k.span;
  const px = clamp(x, 0, xMax);
  if (pts.some((p) => Math.abs(p[0] - px) < k.span * GAP)) return null;
  const i = pts.filter((p) => p[0] < px).length;
  const out = pts.slice();
  out.splice(i, 0, [px, clamp(y, k.lo, k.hi)]);
  return { pts: out, i };
}

/** Tone and lum-vs-sat curves keep their two ends; hue curves keep one point. */
export const canRemove = (key: CurveKey, n: number) => n > (KINDS[key].periodic ? 1 : 2);

/** Core `Curve::eval` as a closure (slopes worked out once): Fritsch-Carlson, periodic for hue, smoothstep when `flat`. */
export function curveFn(key: CurveKey, pts: Pt[], flat = false): (x: number) => number {
  const k = KINDS[key];
  const n = pts.length;
  const m = slopes(pts, k.periodic, flat);
  return (x) => {
    if (n === 0) return k.id(x);
    if (n === 1) return pts[0]![1];
    let i: number;
    if (k.periodic) {
      x = ((x % 360) + 360) % 360;
      if (x < pts[0]![0]) [i, x] = [n - 1, x + 360];
      else i = lastAtOrBefore(pts, x);
    } else if (x <= pts[0]![0]) return pts[0]![1];
    else if (x >= pts[n - 1]![0]) return pts[n - 1]![1];
    else i = lastAtOrBefore(pts, x);
    const j = (i + 1) % n;
    const x1 = j === 0 ? pts[0]![0] + 360 : pts[j]![0];
    const [x0, y0] = pts[i]!;
    const y1 = pts[j]![1];
    const h = x1 - x0;
    const t = Math.min(1, Math.max(0, (x - x0) / h));
    if (flat) {
      const s = t * t * (3 - 2 * t);
      return y0 * (1 - s) + y1 * s;
    }
    const t2 = t * t;
    const t3 = t2 * t;
    return (2 * t3 - 3 * t2 + 1) * y0 + (t3 - 2 * t2 + t) * h * m[i]! + (-2 * t3 + 3 * t2) * y1 + (t3 - t2) * h * m[j]!;
  };
}

function lastAtOrBefore(pts: Pt[], x: number): number {
  for (let i = pts.length - 1; i >= 0; i--) if (pts[i]![0] <= x) return i;
  return 0;
}

function slopes(p: Pt[], periodic: boolean, flat: boolean): number[] {
  const n = p.length;
  if (flat || n < 2) return new Array<number>(n).fill(0);
  const segs = periodic ? n : n - 1;
  const d = Array.from({ length: segs }, (_, k) => {
    const [a, b] = [p[k]!, p[(k + 1) % n]!];
    return (b[1] - a[1]) / (k + 1 === n ? b[0] + 360 - a[0] : b[0] - a[0]);
  });
  const m = Array.from({ length: n }, (_, k) => {
    if (!periodic && k === 0) return d[0]!;
    if (!periodic && k === n - 1) return d[n - 2]!;
    const before = k === 0 ? d[n - 1]! : d[k - 1]!;
    const after = d[k]!;
    return before * after > 0 ? (before + after) / 2 : 0;
  });
  d.forEach((dk, k) => {
    const j = (k + 1) % n;
    if (dk === 0) return void (m[k] = m[j] = 0);
    const a = m[k]! / dk;
    const b = m[j]! / dk;
    const r = a * a + b * b;
    if (r > 9) {
      const t = 3 / Math.sqrt(r);
      m[k] = t * a * dk;
      m[j] = t * b * dk;
    }
  });
  return m;
}
