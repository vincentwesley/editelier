// Crop, straighten and pan/zoom maths for the photo UI (D27). Mirrors crates/editelier-core/src/framing.rs:
// rects are [x, y, w, h] in 0..1 of their parent (the straightened picture for a crop, the crop for pan/zoom).
import type { CropAspect, Framing, Rect } from "./api/types";

export const FULL: Rect = [0, 0, 1, 1];
export const MIN_SIDE = 0.02;
export const NO_FRAMING: Framing = { crop: [...FULL], aspect: "free", angle: 0, pan: null };

export const CROP_ASPECTS: { id: CropAspect; label: string; ratio: number | null }[] = [
  { id: "free", label: "Free", ratio: null },
  { id: "1:1", label: "1:1", ratio: 1 },
  { id: "4:5", label: "4:5", ratio: 4 / 5 },
  { id: "9:16", label: "9:16", ratio: 9 / 16 },
  { id: "16:9", label: "16:9", ratio: 16 / 9 },
];
export const ratioOf = (a: CropAspect) => CROP_ASPECTS.find((x) => x.id === a)?.ratio ?? null;

/** Picture size in pixels (the crop's parent). */
export interface Size {
  w: number;
  h: number;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
/** Width over height of a 0..1 rect that is `ratio` wide in pixels. */
const normRatio = (ratio: number, s: Size) => (ratio * s.h) / s.w;

export function isIdentity(f: Framing | null | undefined): boolean {
  return !f || (f.aspect === "free" && f.angle === 0 && !f.pan && f.crop.every((v, i) => v === FULL[i]));
}

/** The largest rect of pixel aspect `ratio` centred in `crop` (what the core shows for an aspect preset). */
export function fitAspect(crop: Rect, ratio: number | null, s: Size): Rect {
  if (ratio === null) return [...crop];
  const r = normRatio(ratio, s);
  let [x, y, w, h] = crop;
  if (w / h > r) {
    const nw = h * r;
    x += (w - nw) / 2;
    w = nw;
  } else {
    const nh = w / r;
    y += (h - nh) / 2;
    h = nh;
  }
  return [x, y, w, h];
}

/** The part of the crop actually shown after straightening (the core shrinks it about its centre until no empty corner shows). */
export function shownRect(f: Pick<Framing, "crop" | "aspect" | "angle">, s: Size): Rect {
  const [x, y, w, h] = fitAspect(f.crop, ratioOf(f.aspect), s);
  const W = s.w;
  const H = s.h;
  const cx = (x + w / 2) * W;
  const cy = (y + h / 2) * H;
  const cw = w * W;
  const ch = h * H;
  const a = (-f.angle * Math.PI) / 180;
  const [sin, cos] = [Math.sin(a), Math.cos(a)];
  const rot = (px: number, py: number) => [cos * px - sin * py, sin * px + cos * py] as const;
  const [dx, dy] = rot(cx - W / 2, cy - H / 2);
  const sx = clamp(W / 2 + dx, 0, W);
  const sy = clamp(H / 2 + dy, 0, H);
  let k = 1;
  for (const [kx, ky] of [[1, 1], [1, -1], [-1, 1], [-1, -1]] as const) {
    const [vx, vy] = rot((kx * cw) / 2, (ky * ch) / 2);
    for (const [v, p, lim] of [[vx, sx, W], [vy, sy, H]] as const) {
      if (v > 1e-9) k = Math.min(k, (lim - p) / v);
      else if (v < -1e-9) k = Math.min(k, p / -v);
    }
  }
  k = Math.max(k, 1e-3);
  return [x + (w * (1 - k)) / 2, y + (h * (1 - k)) / 2, w * k, h * k];
}

export type Handle = "move" | "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";

/** Crop after dragging `handle` by (dx, dy) in 0..1 of the picture from `start`; stays inside the picture, at least
 * MIN_SIDE a side, and keeps pixel aspect `ratio` when one is set (corners and side handles resize from the opposite side). */
export function dragCrop(start: Rect, handle: Handle, dx: number, dy: number, ratio: number | null, s: Size): Rect {
  const [x, y, w, h] = start;
  if (handle === "move") return [clamp(x + dx, 0, 1 - w), clamp(y + dy, 0, 1 - h), w, h];
  // Which way each axis grows from its anchor: 1 right/down, -1 left/up, 0 about the centre (side handles with a ratio).
  const ex = handle.includes("e") ? 1 : handle.includes("w") ? -1 : 0;
  const ey = handle.includes("s") ? 1 : handle.includes("n") ? -1 : 0;
  if (ratio === null) {
    let [l, t, r, b] = [x, y, x + w, y + h];
    if (ex > 0) r = clamp(r + dx, l + MIN_SIDE, 1);
    if (ex < 0) l = clamp(l + dx, 0, r - MIN_SIDE);
    if (ey > 0) b = clamp(b + dy, t + MIN_SIDE, 1);
    if (ey < 0) t = clamp(t + dy, 0, b - MIN_SIDE);
    return [l, t, r - l, b - t];
  }
  const r = normRatio(ratio, s);
  const ax = ex > 0 ? x : ex < 0 ? x + w : x + w / 2;
  const ay = ey > 0 ? y : ey < 0 ? y + h : y + h / 2;
  // New width: from the horizontal drag, or from the vertical one on top/bottom handles.
  let nw = ex !== 0 ? w + ex * dx : (h + ey * dy) * r;
  if (ex !== 0 && ey !== 0) nw = Math.max(nw, (h + ey * dy) * r); // corners follow the larger pull
  const room = (a: number, e: number) => (e > 0 ? 1 - a : e < 0 ? a : 2 * Math.min(a, 1 - a));
  nw = clamp(nw, Math.max(MIN_SIDE, MIN_SIDE * r), Math.min(room(ax, ex), room(ay, ey) * r));
  const nh = nw / r;
  const nx = ex > 0 ? ax : ex < 0 ? ax - nw : ax - nw / 2;
  const ny = ey > 0 ? ay : ey < 0 ? ay - nh : ay - nh / 2;
  return [nx, ny, nw, nh];
}

/** A crop typed as percentages (keyboard alternative): clamped into the picture, sides at least MIN_SIDE. */
export function cropFromPercent(xp: number, yp: number, wp: number, hp: number): Rect {
  const n = (v: number) => (Number.isFinite(v) ? v / 100 : 0);
  const w = clamp(n(wp), MIN_SIDE, 1);
  const h = clamp(n(hp), MIN_SIDE, 1);
  return [clamp(n(xp), 0, 1 - w), clamp(n(yp), 0, 1 - h), w, h];
}

/** Pan/zoom window from a zoom (1..4, 1 = the whole crop) and a position (-1..1 per axis, 0 = centred). */
export function panRect(zoom: number, px: number, py: number): Rect {
  const side = 1 / clamp(zoom, 1, 1 / MIN_SIDE);
  const at = (p: number) => ((1 - side) * (clamp(p, -1, 1) + 1)) / 2;
  return [at(px), at(py), side, side];
}

/** Inverse of panRect (a square window inside the crop). */
export function panParams(r: Rect): { zoom: number; px: number; py: number } {
  const side = clamp(r[2], MIN_SIDE, 1);
  const pos = (v: number) => (side < 1 ? clamp((2 * v) / (1 - side) - 1, -1, 1) : 0);
  return { zoom: 1 / side, px: pos(r[0]), py: pos(r[1]) };
}

/** Default slow push-in: the whole crop to a centred 120 % zoom, smooth. */
export const DEFAULT_PAN = () => ({ from: panRect(1, 0, 0), to: panRect(1.2, 0, 0), ease: "in_out" as const });

/** Panorama region for `n` slides: the largest centred rect of pixel aspect 4n:5 in an `s`-sized picture (as the Rust
 * carousel split), in 0..1. */
export function panoramaRegion(s: Size, n: number): Rect {
  return fitAspect(FULL, (4 * n) / 5, s);
}
