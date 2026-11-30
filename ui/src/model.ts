// Timeline maths and format data shared by the UI and the mock backend.
import { TICKS_PER_SECOND, type Anim, type AspectId, type Canvas, type Clip, type Ease, type Key, type PresetId, type Project, type Prop, type Rational, type Speed, type Ticks, type Timeline, type Track, type TransitionKind } from "./api/types";

/** Ticks per frame; exact for every common rate (that is why the tick rate is 254,016,000,000). */
export const frameTicks = (r: Rational): Ticks => (TICKS_PER_SECOND * r.den) / r.num;
export const quantize = (t: Ticks, r: Rational): Ticks => Math.round(t / frameTicks(r)) * frameTicks(r);
/** Timeline length: `duration` when the core sends it (speed applied), else the source span. */
export const clipLength = (c: { source_in: Ticks; source_out: Ticks; duration?: Ticks }): Ticks => c.duration ?? c.source_out - c.source_in;

/** Start of each main-track clip (magnetic: packed from zero). */
export function mainStarts(main: Clip[]): Ticks[] {
  const out: Ticks[] = [];
  let t = 0;
  for (const c of main) {
    out.push(t);
    t += clipLength(c);
  }
  return out;
}

const items = (tl: Timeline) => (tl.tracks ?? []).flatMap((t) => t.items);

export function timelineEnd(tl: Timeline): Ticks {
  const main = tl.main.reduce((n, c) => n + clipLength(c), 0);
  return Math.max(main, ...items(tl).map((i) => i.start + i.duration));
}

/** Index of the main-track clip covering `t` (start <= t < end), or -1. Binary search: 200+ clips stay cheap. */
export function mainIndexAt(main: Clip[], starts: Ticks[], t: Ticks): number {
  let lo = 0;
  let hi = main.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (t < starts[mid]!) hi = mid - 1;
    else if (t >= starts[mid]! + clipLength(main[mid]!)) lo = mid + 1;
    else return mid;
  }
  return -1;
}

/** Every edit point on the timeline, sorted (for Up/Down and snapping). */
export function editPoints(tl: Timeline): Ticks[] {
  const s = new Set<Ticks>([0]);
  let t = 0;
  for (const c of tl.main) s.add((t += clipLength(c)));
  for (const i of items(tl)) s.add(i.start).add(i.start + i.duration);
  return [...s].sort((a, b) => a - b);
}

// ---- lanes (top to bottom): ruler, "new video track" zone, video tracks (top track first), main, audio tracks, "new audio track" zone ----
export const LANE = { ruler: 28, newVideo: 36, video: 40, main: 64, audio: 44, newAudio: 44 } as const;
export type LaneKind = keyof typeof LANE;
export interface Lane {
  kind: LaneKind;
  y: number;
  h: number;
  track: Track | null;
}

export function lanes(tl: Timeline | null): Lane[] {
  const tracks = tl?.tracks ?? [];
  const order: [LaneKind, Track | null][] = [
    ["ruler", null],
    ["newVideo", null],
    ...tracks.filter((t) => t.kind === "video").reverse().map((t) => ["video", t] as [LaneKind, Track]),
    ["main", null],
    ...tracks.filter((t) => t.kind === "audio").map((t) => ["audio", t] as [LaneKind, Track]),
    ["newAudio", null],
  ];
  let y = 0;
  return order.map(([kind, track]) => {
    const lane = { kind, y, h: LANE[kind], track };
    y += lane.h;
    return lane;
  });
}

// ---- keyframes (same maths as crates/editelier-core/src/anim.rs) ----
export const PROPS: Record<Prop, { label: string; min: number; max: number; step: number; def: number; unit: string; scale: number }> = {
  x: { label: "Position X", min: -100, max: 100, step: 1, def: 0, unit: "%", scale: 100 },
  y: { label: "Position Y", min: -100, max: 100, step: 1, def: 0, unit: "%", scale: 100 },
  scale: { label: "Scale", min: 0, max: 400, step: 1, def: 1, unit: "%", scale: 100 },
  rotation: { label: "Rotation", min: -360, max: 360, step: 1, def: 0, unit: "°", scale: 1 },
  opacity: { label: "Opacity", min: 0, max: 100, step: 1, def: 1, unit: "%", scale: 100 },
  volume: { label: "Volume", min: -60, max: 12, step: 0.5, def: 0, unit: " dB", scale: 1 },
};

export const EASES: { id: Exclude<Ease, object>; label: string }[] = [
  { id: "linear", label: "Linear" },
  { id: "in", label: "Ease in" },
  { id: "out", label: "Ease out" },
  { id: "in_out", label: "Smooth" },
  { id: "hold", label: "Hold" },
];

function bezier(x1: number, y1: number, x2: number, y2: number, u: number): number {
  const cubic = (p1: number, p2: number, s: number) => 3 * (1 - s) * (1 - s) * s * p1 + 3 * (1 - s) * s * s * p2 + s * s * s;
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 48; i++) {
    const mid = (lo + hi) / 2;
    if (cubic(x1, x2, mid) < u) lo = mid;
    else hi = mid;
  }
  return cubic(y1, y2, (lo + hi) / 2);
}

export function ease(e: Ease, u: number): number {
  u = Math.min(1, Math.max(0, u));
  if (typeof e === "object") return bezier(...e.bezier, u);
  return { hold: u >= 1 ? 1 : 0, linear: u, in: bezier(0.42, 0, 1, 1, u), out: bezier(0, 0, 0.58, 1, u), in_out: bezier(0.42, 0, 0.58, 1, u) }[e];
}

/** Value of `prop` at media time `t`: held before the first key and after the last. */
export function paramAt(anim: Anim, prop: Prop, t: Ticks): number {
  const p = anim[prop];
  if (!p) return PROPS[prop].def;
  if ("fixed" in p) return p.fixed;
  const k = p.keys;
  const i = k.findIndex((x) => x.t > t);
  if (i === 0) return k[0]!.v;
  if (i < 0) return k.at(-1)!.v;
  const a = k[i - 1]!;
  const b = k[i]!;
  return a.v + (b.v - a.v) * ease(a.ease, (t - a.t) / (b.t - a.t));
}

/** The key of `prop` within `tol` of media time `t` (the core snaps key times to whole frames, so pass half a frame). */
export const keyAt = (anim: Anim, prop: Prop, t: Ticks, tol = 0): Key | null => {
  const p = anim[prop];
  return p && "keys" in p ? (p.keys.find((k) => Math.abs(k.t - t) <= tol) ?? null) : null;
};
export const hasKeys = (anim: Anim, prop: Prop) => !!anim[prop] && "keys" in anim[prop]!;

/** Media time at timeline time `t` of something starting at `start` (floored like the core). */
export const mediaTime = (base: Ticks, speed: Speed, start: Ticks, t: Ticks): Ticks => base + Math.floor(((t - start) * speed.num) / speed.den);

/** A speed factor as the closest ratio the core takes (each part 1..=100, lowest terms): 1.5 -> 3/2, 0.3 -> 3/10. */
export function speedRatio(x: number): { num: number; den: number } {
  const v = Math.min(10, Math.max(0.1, x));
  let best = { num: 1, den: 1 };
  for (let den = 1; den <= 100; den++) {
    const num = Math.min(100, Math.max(1, Math.round(v * den)));
    if (Math.abs(num / den - v) < Math.abs(best.num / best.den - v) - 1e-12) best = { num, den };
  }
  return best;
}

/**
 * Longest transition (in frames) the cut after main clip `i` can take: at most half of either clip, and centred on the
 * cut it needs spare footage after the outgoing clip's out point and before the incoming clip's in point (as the core).
 */
export function transitionMax(p: Project, i: number): number {
  const main = p.timeline.main;
  const a = main[i];
  const b = main[i + 1];
  if (!a || !b) return 0;
  const f = frameTicks(p.canvas.frame_rate);
  const m = p.media.find((x) => x.id === a.media_id);
  const end = !m || m.kind === "image" ? Infinity : m.probe.duration;
  const tail = Math.floor(((end - a.source_out) * a.speed.den) / a.speed.num / f);
  const head = Math.floor((b.source_in * b.speed.den) / b.speed.num / f);
  const half = (c: Clip) => Math.floor(Math.round(clipLength(c) / f) / 2);
  return Math.max(0, Math.min(half(a), half(b), 2 * tail, 2 * head + 1));
}

/** Index of the main clip whose end is the cut nearest `t` (the last clip has no cut after it), or -1. */
export function cutNear(main: Clip[], t: Ticks): number {
  const starts = mainStarts(main);
  let best = -1;
  for (let i = 0; i + 1 < main.length; i++) if (best < 0 || Math.abs(starts[i + 1]! - t) < Math.abs(starts[best + 1]! - t)) best = i;
  return best;
}

/** Speed presets as exact ratios (the core keeps num/den, so 1/4 stays exact). */
export const SPEEDS: { label: string; num: number; den: number }[] = [
  { label: "0.25×", num: 1, den: 4 },
  { label: "0.5×", num: 1, den: 2 },
  { label: "0.75×", num: 3, den: 4 },
  { label: "1×", num: 1, den: 1 },
  { label: "1.5×", num: 3, den: 2 },
  { label: "2×", num: 2, den: 1 },
  { label: "4×", num: 4, den: 1 },
];

export const TRANSITIONS: { id: TransitionKind; label: string }[] = [
  { id: "dissolve", label: "Dissolve" },
  { id: "dip_black", label: "Dip to black" },
  { id: "dip_white", label: "Dip to white" },
  { id: "wipe_left", label: "Wipe left" },
  { id: "wipe_right", label: "Wipe right" },
];

export const NTSC: Rational ={ num: 30000, den: 1001 };

export const ASPECTS: Record<AspectId, { label: string; hint: string; canvas: Canvas; preset: PresetId }> = {
  "16:9": { label: "YouTube video", hint: "16:9 landscape", canvas: { aspect: "16:9", width: 1920, height: 1080, frame_rate: NTSC }, preset: "youtube-1080" },
  "9:16": { label: "Short, Reel or TikTok", hint: "9:16 vertical", canvas: { aspect: "9:16", width: 1080, height: 1920, frame_rate: NTSC }, preset: "tiktok" },
  "1:1": { label: "Square post", hint: "1:1", canvas: { aspect: "1:1", width: 1080, height: 1080, frame_rate: NTSC }, preset: "master" },
  "4:5": { label: "Instagram post", hint: "4:5 portrait", canvas: { aspect: "4:5", width: 1080, height: 1350, frame_rate: NTSC }, preset: "instagram-45" },
};

/** `loudness`: the export loudness target in LUFS (true peak -1 dBTP), or null for none (masters keep their level). */
export const PRESETS: Record<PresetId, { label: string; summary: string; aspect: AspectId | null; loudness: number | null }> = {
  "youtube-1080": { label: "YouTube 1080p", summary: "1920×1080, H.264 + AAC, up to 60 fps", aspect: "16:9", loudness: -14 },
  "youtube-4k": { label: "YouTube 4K", summary: "3840×2160, H.264 + AAC, high bitrate", aspect: "16:9", loudness: -14 },
  tiktok: { label: "TikTok", summary: "1080×1920 vertical, H.264 + AAC", aspect: "9:16", loudness: -14 },
  "instagram-reel": { label: "Instagram Reel", summary: "1080×1920 vertical, H.264 + AAC", aspect: "9:16", loudness: -14 },
  "instagram-45": { label: "Instagram 4:5", summary: "1080×1350 portrait, H.264 + AAC", aspect: "4:5", loudness: -14 },
  master: { label: "Master file", summary: "Project size and frame rate, highest quality", aspect: null, loudness: null },
  "youtube-av1": { label: "YouTube 1080p AV1", summary: "1920×1080, AV1 + Opus, royalty-free, slower", aspect: "16:9", loudness: -14 },
  "master-av1": { label: "Master file AV1", summary: "Project size, AV1 + Opus, royalty-free, slower", aspect: null, loudness: null },
  broadcast: { label: "Broadcast (EBU R 128)", summary: "1920×1080, H.264 + AAC, -23 LUFS for TV", aspect: "16:9", loudness: -23 },
};
