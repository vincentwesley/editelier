// Timeline on one <canvas>, drawn only for the visible span (binary search into the magnetic main track), so 200+ clips
// scroll at display rate. Native horizontal scrolling: a wide spacer scrolls under a sticky, viewport-sized canvas.
// Lanes (model.ts `lanes`): video tracks above the main track, audio tracks below, and a drop zone at each end that makes
// a new track. Track headers on the left are real buttons (reorder, remove); mixing lives in the Mixer tab.
import { TICKS_PER_SECOND as S, type Anim, type Item, type Project, type Speed, type Strip, type Ticks, type Track } from "./api/types";
import { $, announce, h } from "./dom";
import { clipLength, editPoints, lanes, mainIndexAt, mainStarts, quantize, timelineEnd, type Lane } from "./model";
import { edit, state, subscribe, update } from "./state";
import { formatTimecode } from "./timecode";

const EDGE = 6; // px either side of a clip edge that grabs a trim handle
const SNAP = 8; // px snapping distance
export const ZOOM = { min: 2, max: 2000 };

type Hit = { lane: Lane; id: string; start: Ticks; end: Ticks; index: number; edge: "in" | "out" | null; item: Item | null };
type Drag =
  | { kind: "scrub" }
  | { kind: "trim"; hit: Hit; x0: number; t: Ticks }
  | { kind: "move"; hit: Hit; x0: number; moved: boolean; t: Ticks; index: number; lane: Lane };
type Drop = { lane: Lane; t: Ticks; index: number };

let scroller: HTMLElement;
let spacer: HTMLElement;
let canvas: HTMLCanvasElement;
let ctx: CanvasRenderingContext2D;
let drag: Drag | null = null;
let dropMedia: string | null = null;
let dropAt: Drop | null = null;
let snapLine: Ticks | null = null;
let points: { project: Project | null; list: Ticks[] } = { project: null, list: [] };
let laneCache: { project: Project | null; list: Lane[] } = { project: null, list: lanes(null) };
const images = new Map<string, HTMLImageElement>();

const project = () => state.snap?.project ?? null;
export const isLocked = (track: string | undefined) => !!track && state.locked.includes(track);
const laneList = () => {
  const p = project();
  if (laneCache.project !== p) laneCache = { project: p, list: lanes(p?.timeline ?? null) };
  return laneCache.list;
};
const height = () => {
  const l = laneList().at(-1)!;
  return l.y + l.h;
};
const toX = (t: Ticks) => (t / S) * state.pxPerSec - scroller.scrollLeft;
const toT = (x: number) => Math.max(0, ((x + scroller.scrollLeft) / state.pxPerSec) * S);
const localX = (e: { clientX: number }) => e.clientX - canvas.getBoundingClientRect().left;
const localY = (e: { clientY: number }) => e.clientY - canvas.getBoundingClientRect().top;
const laneAt = (y: number): Lane | null => laneList().find((l) => y >= l.y && y < l.y + l.h) ?? null;
const mainLane = () => laneList().find((l) => l.kind === "main")!;
/** Timeline time of media time `k` inside something starting at `start` (inverse of model.ts `mediaTime`). */
const keyX = (k: Ticks, base: Ticks, speed: Speed, start: Ticks) => toX(start + ((k - base) * speed.den) / speed.num);

/** Snaps `t` to the nearest edit point, mark or the playhead within SNAP px. Alt held = no snapping. */
function snap(t: Ticks, alt: boolean, skipPlayhead = false): Ticks {
  snapLine = null;
  const p = project();
  if (!p || !state.snapping || alt) return p ? quantize(t, p.canvas.frame_rate) : t;
  if (points.project !== p) points = { project: p, list: editPoints(p.timeline) };
  const cands = [...points.list, state.markIn, state.markOut, skipPlayhead ? null : state.playhead].filter((v): v is Ticks => v !== null);
  let best = quantize(t, p.canvas.frame_rate);
  let dist = (SNAP / state.pxPerSec) * S;
  for (const c of cands)
    if (Math.abs(c - t) < dist) {
      dist = Math.abs(c - t);
      best = c;
      snapLine = c;
    }
  return best;
}

function hitTest(x: number, y: number): Hit | null {
  const p = project();
  const lane = laneAt(y);
  if (!p || !lane) return null;
  const t = toT(x);
  const tl = p.timeline;
  const mk = (id: string, start: Ticks, end: Ticks, index: number, item: Item | null): Hit => {
    const xs = toX(start);
    const xe = toX(end);
    const roomy = xe - xs > EDGE * 3;
    return { lane, id, start, end, index, item, edge: roomy && Math.abs(x - xs) <= EDGE ? "in" : roomy && Math.abs(x - xe) <= EDGE ? "out" : null };
  };
  if (lane.kind === "main") {
    const starts = mainStarts(tl.main);
    const i = mainIndexAt(tl.main, starts, Math.max(0, t));
    if (i < 0) return null;
    return mk(tl.main[i]!.id, starts[i]!, starts[i]! + clipLength(tl.main[i]!), i, null);
  }
  const items = lane.track?.items ?? [];
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i]!;
    if (t >= it.start && t < it.start + it.duration) return mk(it.id, it.start, it.start + it.duration, i, it);
  }
  return null;
}

/** Main-track insertion index nearest to `t` (a boundary between clips). */
function insertIndex(t: Ticks): { index: number; t: Ticks } {
  const p = project()!;
  const starts = mainStarts(p.timeline.main);
  let best = { index: 0, t: 0 };
  for (let i = 0; i <= starts.length; i++) {
    const b = i < starts.length ? starts[i]! : starts.length ? starts.at(-1)! + clipLength(p.timeline.main.at(-1)!) : 0;
    if (Math.abs(b - t) <= Math.abs(best.t - t)) best = { index: i, t: b };
  }
  return best;
}

function colors() {
  const cs = getComputedStyle(document.documentElement);
  const v = (n: string) => cs.getPropertyValue(n).trim();
  return { bg: v("--bg"), elev: v("--bg-elev"), fg: v("--fg"), muted: v("--fg-muted"), soft: v("--border-soft"), border: v("--border"), accent: v("--accent"), fx1: v("--fx-1"), fx2: v("--fx-2"), fx3: v("--fx-3"), warn: v("--warn"), focus: v("--focus") };
}
type Colors = ReturnType<typeof colors>;

function hash(s: string): number {
  let x = 2166136261;
  for (const ch of s) x = Math.imul(x ^ ch.charCodeAt(0), 16777619);
  return x >>> 0;
}

function thumb(url: string): HTMLImageElement | null {
  let img = images.get(url);
  if (!img) {
    img = new Image();
    img.onload = () => draw();
    img.src = url;
    images.set(url, img);
  }
  return img.complete && img.naturalWidth ? img : null;
}

function clipBox(x0: number, x1: number, y: number, hgt: number, fill: string, label: string, selected: boolean, c: Colors) {
  const x = Math.max(x0, -2);
  const w = Math.min(x1, canvas.clientWidth + 2) - x;
  if (w <= 0) return;
  ctx.globalAlpha = 0.28;
  ctx.fillStyle = fill;
  ctx.fillRect(x, y + 3, w, hgt - 6);
  ctx.globalAlpha = 1;
  ctx.strokeStyle = selected ? c.fg : fill;
  ctx.lineWidth = selected ? 2 : 1;
  ctx.strokeRect(x0 + 0.5, y + 3.5, x1 - x0 - 1, hgt - 7);
  if (selected) {
    ctx.fillStyle = c.fg;
    ctx.fillRect(x0, y + 3, 4, hgt - 6);
    ctx.fillRect(x1 - 4, y + 3, 4, hgt - 6);
  }
  if (w > 24) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(x, y, w - 4, hgt);
    ctx.clip();
    ctx.fillStyle = c.fg;
    ctx.fillText(label, Math.max(x0, 0) + 8, y + 18);
    ctx.restore();
  }
}

/** Keyframe diamonds of the selected clip, along the bottom of its lane. */
function diamonds(anim: Anim, base: Ticks, speed: Speed, start: Ticks, end: Ticks, y: number, c: Colors) {
  ctx.fillStyle = c.warn;
  const seen = new Set<number>();
  for (const p of Object.values(anim))
    if (p && "keys" in p)
      for (const k of p.keys) {
        const x = Math.round(keyX(k.t, base, speed, start));
        if (seen.has(x) || x < toX(start) - 1 || x > toX(end) + 1) continue;
        seen.add(x);
        ctx.beginPath();
        ctx.moveTo(x, y - 9);
        ctx.lineTo(x + 4, y - 5);
        ctx.lineTo(x, y - 1);
        ctx.lineTo(x - 4, y - 5);
        ctx.fill();
      }
}

function rulerStep(): number {
  for (const s of [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800]) if (s * state.pxPerSec >= 90) return s;
  return 3600;
}

function drawItems(p: Project, lane: Lane, t0: Ticks, t1: Ticks, c: Colors) {
  const tr = lane.track!;
  const media = new Map(p.media.map((m) => [m.id, m]));
  const music = new Map(p.timeline.music.map((m) => [m.id, m]));
  const main = mainLane();
  const W = canvas.clientWidth;
  for (const it of tr.items) {
    let s = it.start;
    const mv = drag?.kind === "move" && drag.moved && drag.hit.id === it.id ? drag : null;
    if (mv) {
      if (mv.lane.track?.id !== tr.id) continue; // drawn on the lane it is going to
      s = mv.t;
    }
    if (s > t1 || s + it.duration < t0) continue;
    const x0 = toX(s);
    const x1 = toX(s + it.duration);
    const sel = state.selection === it.id;
    ctx.globalAlpha = isLocked(tr.id) ? 0.5 : 1;
    if (it.kind === "audio") {
      const m = music.get(it.id);
      // Waveform placeholder until the core sends peaks: stable pseudo-random bars, scaled by gain.
      ctx.fillStyle = c.fx2;
      const gain = Math.min(1.6, 10 ** ((m?.gain_db ?? 0) / 20));
      const mid = lane.y + lane.h / 2 + 4;
      for (let x = Math.max(x0, 0) + 2; x < Math.min(x1, W) - 2; x += 3) {
        const k = Math.floor((x + scroller.scrollLeft) / 3);
        const amp = ((hash(it.id + k) % 100) / 100) * 0.7 + 0.2;
        const hgt = Math.min(lane.h - 22, amp * (lane.h - 22) * gain);
        ctx.fillRect(x, mid - hgt / 2, 2, hgt);
      }
      clipBox(x0, x1, lane.y, lane.h, c.fx2, media.get(it.media_id ?? "")?.name ?? "Sound", sel, c);
      if (m && (m.fade_in || m.fade_out)) {
        ctx.strokeStyle = c.fg;
        ctx.lineWidth = 1;
        ctx.beginPath();
        if (m.fade_in) {
          ctx.moveTo(x0, lane.y + lane.h - 4);
          ctx.lineTo(toX(s + m.fade_in), lane.y + 4);
        }
        if (m.fade_out) {
          ctx.moveTo(toX(s + it.duration - m.fade_out), lane.y + 4);
          ctx.lineTo(x1, lane.y + lane.h - 4);
        }
        ctx.stroke();
      }
    } else {
      const fill = it.kind === "title" ? c.fx3 : c.fx1;
      const label = it.kind === "title" ? it.text || "Title" : (media.get(it.media_id ?? "")?.name ?? "Missing media");
      clipBox(x0, x1, lane.y, lane.h, fill, label, sel, c);
    }
    // Link marker: a connection line from a linked item's start down (or up) to the main track, ending in a square.
    if (it.anchor && x0 > -4 && x0 < W + 4) {
      const fromY = lane.y < main.y ? lane.y + lane.h - 3 : lane.y + 3;
      const toY = lane.y < main.y ? main.y + 3 : main.y + main.h - 3;
      ctx.fillStyle = it.kind === "audio" ? c.fx2 : it.kind === "title" ? c.fx3 : c.fx1;
      ctx.fillRect(Math.round(x0) + 1, Math.min(fromY, toY), 2, Math.abs(toY - fromY));
      ctx.fillRect(Math.round(x0) - 1, toY - 3, 6, 6);
    }
    if (sel) diamonds(it.anim, it.key_base, it.speed, s, s + it.duration, lane.y + lane.h - 3, c);
    ctx.globalAlpha = 1;
  }
}

export function draw(): void {
  if (!ctx) return;
  const p = project();
  const W = canvas.clientWidth;
  const H = height();
  const c = colors();
  const ls = laneList();
  const dpr = devicePixelRatio;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = c.bg;
  ctx.fillRect(0, 0, W, H);
  ctx.fillStyle = c.elev;
  ctx.fillRect(0, 0, W, ls[0]!.h);
  ctx.fillStyle = c.soft;
  for (const l of ls.slice(1)) ctx.fillRect(0, l.y, W, 1);
  ctx.fillRect(0, H - 1, W, 1);
  if (!p) return;
  const fr = p.canvas.frame_rate;
  const t0 = toT(0);
  const t1 = toT(W);
  const RULER = ls[0]!.h;
  const main = mainLane();
  ctx.font = "500 12px Inter, system-ui, sans-serif";
  ctx.textBaseline = "alphabetic";

  // Ruler.
  const step = rulerStep();
  ctx.fillStyle = c.muted;
  for (let s = Math.floor(t0 / S / step) * step; s * S <= t1; s += step) {
    const x = Math.round(toX(s * S)) + 0.5;
    ctx.fillRect(x, RULER - 10, 1, 10);
    ctx.font = "11px 'JetBrains Mono', ui-monospace, monospace";
    ctx.fillText(formatTimecode(s * S, fr).slice(3), x + 4, 13);
  }
  ctx.font = "500 12px Inter, system-ui, sans-serif";
  if (state.markIn !== null || state.markOut !== null) {
    const a = toX(state.markIn ?? 0);
    const b = toX(state.markOut ?? timelineEnd(p.timeline));
    ctx.fillStyle = c.focus;
    ctx.globalAlpha = 0.1; // the marked range shades every track, so it reads as "this part"
    ctx.fillRect(a, RULER, b - a, H - RULER);
    ctx.globalAlpha = 0.6;
    ctx.fillRect(a, RULER - 6, b - a, 6);
    ctx.globalAlpha = 1;
    ctx.fillRect(a, RULER - 12, 2, 12);
    ctx.fillRect(b - 2, RULER - 12, 2, 12);
  }

  const tl = p.timeline;
  const media = new Map(p.media.map((m) => [m.id, m]));
  // Empty-state hints (research 03 §6): the next step, not just a blank track.
  ctx.fillStyle = c.muted;
  if (!tl.main.length && !dropAt) ctx.fillText(p.media.length ? "Drag a clip here, or press + next to it in Media" : "Import clips in the Media panel, then drag them here", 16, main.y + main.h / 2 + 4);
  for (const l of ls)
    if ((l.kind === "newVideo" || l.kind === "newAudio") && p.media.length && (!dropAt || dropAt.lane !== l))
      ctx.fillText(l.kind === "newVideo" ? "Drop here for a new video track (layers over the main track)" : "Drop sound here for a new audio track", 16, l.y + l.h / 2 + 4);

  // Main track: binary search to the first visible clip, stop past the right edge.
  const starts = mainStarts(tl.main);
  let i = Math.max(0, mainIndexAt(tl.main, starts, t0));
  if (tl.main.length && t0 >= starts.at(-1)! + clipLength(tl.main.at(-1)!)) i = tl.main.length;
  for (; i < tl.main.length && starts[i]! <= t1; i++) {
    const clip = tl.main[i]!;
    const m = media.get(clip.media_id);
    const x0 = toX(starts[i]!);
    const x1 = toX(starts[i]! + clipLength(clip));
    const moving = drag?.kind === "move" && drag.moved && drag.hit.id === clip.id;
    if (moving) ctx.globalAlpha = 0.4;
    const sel = state.selection === clip.id;
    const speed = clip.speed.num !== clip.speed.den ? ` ${+(clip.speed.num / clip.speed.den).toFixed(2)}×` : "";
    clipBox(x0, x1, main.y, main.h, c.accent, (m?.name ?? "Missing media") + speed, sel || state.picked.includes(clip.id), c);
    const img = m?.thumbnail ? thumb(m.thumbnail) : null;
    if (img && x1 - x0 > 72) {
      const th = main.h - 32;
      ctx.drawImage(img, Math.max(x0, 0) + 6, main.y + 24, (th * 16) / 9, th);
    }
    ctx.globalAlpha = 1;
    if (sel) diamonds(clip.anim, clip.source_in, clip.speed, starts[i]!, starts[i]! + clipLength(clip), main.y + main.h - 3, c);
    // Transition on the cut after this clip: a bow-tie over its window.
    if (clip.out && i + 1 < tl.main.length) {
      const f = (fr.den * S) / fr.num;
      const n = Math.round(clip.out.duration / f);
      const cut = starts[i]! + clipLength(clip);
      const a = toX(cut - Math.floor(n / 2) * f);
      const b = toX(cut + (n - Math.floor(n / 2)) * f);
      const y0 = main.y + 4;
      const y1 = main.y + 22;
      ctx.fillStyle = c.fg;
      ctx.globalAlpha = 0.85;
      ctx.beginPath();
      ctx.moveTo(a, y0);
      ctx.lineTo(b, y1);
      ctx.lineTo(b, y0);
      ctx.lineTo(a, y1);
      ctx.closePath();
      ctx.fill();
      ctx.globalAlpha = 1;
    }
  }
  for (const l of ls) if (l.track) drawItems(p, l, t0, t1, c);
  // An item being dragged onto another lane of its kind.
  if (drag?.kind === "move" && drag.moved && drag.hit.item && drag.lane !== drag.hit.lane) {
    const it = drag.hit.item;
    ctx.globalAlpha = 0.6;
    clipBox(toX(drag.t), toX(drag.t + it.duration), drag.lane.y, drag.lane.h, c.focus, it.text ?? media.get(it.media_id ?? "")?.name ?? "", true, c);
    ctx.globalAlpha = 1;
  }

  // Trim preview: outline the clip's new extent.
  if (drag?.kind === "trim") {
    const { hit } = drag;
    const a = hit.edge === "in" ? drag.t : hit.start;
    const b = hit.edge === "out" ? drag.t : hit.end;
    ctx.strokeStyle = c.focus;
    ctx.lineWidth = 2;
    ctx.strokeRect(toX(a), hit.lane.y + 2, toX(b) - toX(a), hit.lane.h - 4);
  }
  // Insertion marker (reorder or drop from the bin).
  const ins = drag?.kind === "move" && drag.moved && drag.hit.lane.kind === "main" ? insertIndex(drag.t) : dropAt?.lane.kind === "main" ? dropAt : null;
  if (ins) {
    ctx.fillStyle = c.focus;
    ctx.fillRect(toX(ins.t) - 1, main.y, 3, main.h);
  }
  if (dropAt && dropAt.lane.kind !== "main") {
    ctx.fillStyle = c.focus;
    ctx.globalAlpha = 0.15;
    ctx.fillRect(0, dropAt.lane.y, W, dropAt.lane.h);
    ctx.globalAlpha = 1;
    ctx.fillRect(toX(dropAt.t) - 1, dropAt.lane.y, 3, dropAt.lane.h);
  }
  // Snapping indicator.
  if (snapLine !== null && drag) {
    const x = Math.round(toX(snapLine)) + 0.5;
    ctx.strokeStyle = c.warn;
    ctx.setLineDash([4, 3]);
    ctx.beginPath();
    ctx.moveTo(x, RULER);
    ctx.lineTo(x, H);
    ctx.stroke();
    ctx.setLineDash([]);
  }
  // Playhead.
  const px = Math.round(toX(state.playhead));
  ctx.fillStyle = c.accent;
  ctx.fillRect(px - 1, 0, 2, H);
  ctx.beginPath();
  ctx.moveTo(px - 6, 0);
  ctx.lineTo(px + 6, 0);
  ctx.lineTo(px, 8);
  ctx.fill();
}

let raf = 0;
const redraw = () => {
  if (!raf) raf = requestAnimationFrame(() => ((raf = 0), draw()));
};

function sizeSpacer(): void {
  const p = project();
  const end = p ? timelineEnd(p.timeline) : 0;
  spacer.style.width = `${Math.max(scroller.clientWidth, (end / S + 30) * state.pxPerSec)}px`;
}

function resize(): void {
  const w = scroller.clientWidth;
  const H = height();
  canvas.width = Math.round(w * devicePixelRatio);
  canvas.height = Math.round(H * devicePixelRatio);
  canvas.style.width = `${w}px`;
  canvas.style.height = `${H}px`;
  sizeSpacer();
  draw();
}

/** Zoom keeping the time under `anchorX` (canvas px; default the playhead) still. */
export function setZoom(px: number, anchorX?: number): void {
  const next = Math.min(ZOOM.max, Math.max(ZOOM.min, px));
  const ax = anchorX ?? Math.min(Math.max(toX(state.playhead), 0), scroller.clientWidth);
  const t = toT(ax);
  state.pxPerSec = next;
  sizeSpacer();
  scroller.scrollLeft = (t / S) * next - ax;
  update({ pxPerSec: next });
}

export function zoomFit(): void {
  const p = project();
  const secs = Math.max(10, p ? timelineEnd(p.timeline) / S : 0);
  setZoom((scroller.clientWidth - 40) / secs, 0);
  scroller.scrollLeft = 0;
}

export function setDropMedia(id: string | null): void {
  dropMedia = id;
  if (!id) dropAt = null;
  redraw();
}

/** Adds a track of `kind` and returns its id (null if the edit failed). */
export async function addTrack(kind: Track["kind"]): Promise<string | null> {
  const before = new Set(project()?.timeline.tracks.map((t) => t.id));
  if (!(await edit("track.add", { kind }))) return null;
  return project()?.timeline.tracks.find((t) => !before.has(t.id))?.id ?? null;
}

/** Moves a track one lane up or down among tracks of its kind (on screen: video tracks stack upwards). */
function moveTrack(tr: Track, dir: "up" | "down"): void {
  const all = project()!.timeline.tracks;
  const same = all.filter((t) => t.kind === tr.kind);
  const k = same.indexOf(tr);
  const later = tr.kind === "video" ? dir === "up" : dir === "down";
  const other = same[later ? k + 1 : k - 1];
  if (other) void edit("track.move", { track_id: tr.id, index: all.indexOf(other) });
}

function syncHeaders(p: Project | null): void {
  const box = $("#tl-labels");
  // Header buttons are rebuilt on every edit: keep keyboard focus on the same button.
  const focused = box.contains(document.activeElement) ? document.activeElement!.getAttribute("aria-label") : null;
  const ls = laneList();
  box.style.gridTemplateRows = ls.map((l) => `${l.h}px`).join(" ");
  box.replaceChildren(
    ...ls.map((l) => {
      const cls = `tl__label tl__label--${l.kind}`;
      if (l.kind === "ruler") return h("div", { class: cls });
      const toggle = (label: string, text: string, on: boolean, onclick: () => void) => h("button", { type: "button", class: "tl__btn", "aria-label": label, title: label, "aria-pressed": String(on), disabled: !p, onclick }, text);
      const mixButtons = (name: string, id: string | null, mix: Strip) => [
        toggle(`Mute ${name}`, "M", mix.mute, () => void edit("mix.set", { track_id: id, mix: { ...mix, mute: !mix.mute } })),
        toggle(`Solo ${name}`, "S", mix.solo, () => void edit("mix.set", { track_id: id, mix: { ...mix, solo: !mix.solo } })),
      ];
      if (l.kind === "main") return h("div", { class: cls, role: "group", "aria-label": "Main track" }, h("span", { class: "tl__name" }, "Main"), ...(p ? mixButtons("Main", null, p.timeline.main_mix) : []));
      if (l.kind === "newVideo" || l.kind === "newAudio") {
        const video = l.kind === "newVideo";
        return h("div", { class: cls }, h("button", { type: "button", class: "tl__add", "data-action": video ? "addVideoTrack" : "addAudioTrack", disabled: !p }, video ? "+ Video track" : "+ Audio track"));
      }
      const tr = l.track!;
      const same = p!.timeline.tracks.filter((t) => t.kind === tr.kind);
      const k = same.indexOf(tr);
      const topmost = tr.kind === "video" ? k === same.length - 1 : k === 0;
      const lowest = tr.kind === "video" ? k === 0 : k === same.length - 1;
      const btn = (label: string, text: string, disabled: boolean, onclick: () => void) => h("button", { type: "button", class: "tl__btn", "aria-label": label, title: label, disabled, onclick }, text);
      return h(
        "div",
        { class: cls, role: "group", "aria-label": `${tr.name} track` },
        h("span", { class: "tl__name", title: tr.name }, tr.name),
        ...mixButtons(tr.name, tr.id, tr.mix),
        toggle(`Lock ${tr.name}`, "L", isLocked(tr.id), () => update({ locked: isLocked(tr.id) ? state.locked.filter((x) => x !== tr.id) : [...state.locked, tr.id] })),
        btn(`Move ${tr.name} up`, "↑", topmost, () => moveTrack(tr, "up")),
        btn(`Move ${tr.name} down`, "↓", lowest, () => moveTrack(tr, "down")),
        btn(`Remove ${tr.name}${tr.items.length ? ` and its ${tr.items.length} ${tr.items.length === 1 ? "clip" : "clips"}` : ""}`, "×", false, () => void edit("track.remove", { track_id: tr.id })),
      );
    }),
  );
  if (focused) box.querySelector<HTMLElement>(`[aria-label="${CSS.escape(focused)}"]`)?.focus();
}

function syncList(p: Project | null): void {
  const list = $("#tl-clips");
  if (!p) return list.replaceChildren();
  const fr = p.canvas.frame_rate;
  const names = new Map(p.media.map((m) => [m.id, m.name]));
  const starts = mainStarts(p.timeline.main);
  const n = p.timeline.main.length;
  const idx = new Map(p.timeline.main.map((c, i) => [c.id, i + 1]));
  list.replaceChildren(
    ...p.timeline.main.map((c, i) => h("li", { "data-id": c.id }, `Clip ${i + 1} of ${n}: ${names.get(c.media_id) ?? "missing"}, ${formatTimecode(clipLength(c), fr)} long, at ${formatTimecode(starts[i]!, fr)}`)),
    ...p.timeline.tracks.flatMap((tr) =>
      tr.items.map((it) => {
        const what = it.kind === "title" ? `Title: ${it.text}` : it.kind === "audio" && tr.name === "Music" ? `Music: ${names.get(it.media_id ?? "") ?? "missing"}` : `${tr.name}: ${names.get(it.media_id ?? "") ?? "missing"}`;
        const link = it.anchor ? `, linked to clip ${idx.get(it.anchor) ?? "?"}` : "";
        return h("li", { "data-id": it.id }, `${what}, at ${formatTimecode(it.start, fr)}${link}`);
      }),
    ),
  );
}

/** Items under the playhead, top lane to bottom, with the main clip in its place (Alt+Up / Alt+Down). */
export function stackAt(p: Project, t: Ticks): string[] {
  const out: string[] = [];
  const starts = mainStarts(p.timeline.main);
  for (const l of lanes(p.timeline)) {
    if (l.kind === "main") {
      const i = mainIndexAt(p.timeline.main, starts, t);
      if (i >= 0) out.push(p.timeline.main[i]!.id);
    } else if (l.track) for (const it of [...l.track.items].reverse()) if (t >= it.start && t < it.start + it.duration) out.push(it.id);
  }
  return out;
}

export function initTimeline(seek: (t: Ticks) => void): void {
  scroller = $("#tl-scroll");
  spacer = $("#tl-spacer");
  canvas = $<HTMLCanvasElement>("#tl-canvas");
  ctx = canvas.getContext("2d", { alpha: false })!;
  new ResizeObserver(resize).observe(scroller);
  new MutationObserver(redraw).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  scroller.addEventListener("scroll", redraw, { passive: true });
  syncHeaders(null);

  let lastProject: Project | null = null;
  let lastPx = 0;
  let lastHeight = height();
  let lastLocked = state.locked;
  subscribe((s) => {
    const p = s.snap?.project ?? null;
    if (s.locked !== lastLocked) {
      lastLocked = s.locked;
      syncHeaders(p);
    }
    if (p !== lastProject || s.pxPerSec !== lastPx) {
      if (p !== lastProject) {
        syncList(p);
        syncHeaders(p);
        if (height() !== lastHeight) {
          lastHeight = height();
          resize();
        }
      }
      lastProject = p;
      lastPx = s.pxPerSec;
      sizeSpacer();
    }
    // Follow the playhead while playing.
    if (s.rate) {
      const x = toX(s.playhead);
      if (x < 0 || x > scroller.clientWidth - 20) scroller.scrollLeft += x - 40;
    }
    draw();
  });

  // Ctrl+wheel zooms around the pointer; plain wheel scrolls sideways (Shift+wheel scrolls the lanes when they overflow).
  scroller.addEventListener(
    "wheel",
    (e) => {
      if (e.ctrlKey) {
        e.preventDefault();
        setZoom(state.pxPerSec * Math.exp(-e.deltaY * 0.0015), localX(e));
      } else if (!e.shiftKey && Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        scroller.scrollLeft += e.deltaY;
      }
    },
    { passive: false },
  );

  canvas.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !project()) return;
    const x = localX(e);
    const y = localY(e);
    scroller.focus({ preventScroll: true });
    canvas.setPointerCapture(e.pointerId);
    if (y < laneList()[0]!.h) {
      drag = { kind: "scrub" };
      seek(snap(toT(x), e.altKey, true));
      return;
    }
    const hit = hitTest(x, y);
    // Ctrl/Shift-click adds main clips to the selection (for grading several at once); no drag.
    if ((e.ctrlKey || e.shiftKey) && hit?.lane.kind === "main" && state.selection && state.selection !== hit.id) {
      const on = state.picked.includes(hit.id);
      update({ picked: on ? state.picked.filter((id) => id !== hit.id) : [...state.picked, hit.id] });
      return;
    }
    update({ selection: hit?.id ?? null, picked: [] });
    if (!hit) {
      drag = { kind: "scrub" };
      seek(snap(toT(x), e.altKey, true));
    } else if (isLocked(hit.lane.track?.id)) announce(`${hit.lane.track!.name} is locked`);
    else if (hit.edge) drag = { kind: "trim", hit, x0: x, t: hit.edge === "in" ? hit.start : hit.end };
    else drag = { kind: "move", hit, x0: x, moved: false, t: hit.start, index: hit.index, lane: hit.lane };
  });

  canvas.addEventListener("pointermove", (e) => {
    const x = localX(e);
    if (!drag) {
      const hit = hitTest(x, localY(e));
      canvas.style.cursor = hit?.edge ? "ew-resize" : hit ? "grab" : "default";
      return;
    }
    if (drag.kind === "scrub") seek(snap(toT(x), e.altKey, true));
    else if (drag.kind === "trim") drag.t = snap(toT(x), e.altKey);
    else {
      if (!drag.moved && Math.abs(x - drag.x0) < 4) return;
      drag.moved = true;
      canvas.style.cursor = "grabbing";
      const raw = drag.hit.start + ((x - drag.x0) / state.pxPerSec) * S;
      if (drag.hit.lane.kind === "main") drag.t = toT(x);
      else {
        drag.t = snap(Math.max(0, raw), e.altKey);
        const over = laneAt(localY(e));
        if (over?.track && over.track.kind === drag.hit.lane.track!.kind && !isLocked(over.track.id)) drag.lane = over;
      }
    }
    redraw();
  });

  const finish = (commit: boolean) => {
    const d = drag;
    drag = null;
    snapLine = null;
    canvas.style.cursor = "default";
    redraw();
    if (!d || !commit) return;
    if (d.kind === "trim") {
      if (d.hit.item) {
        if (d.t !== (d.hit.edge === "in" ? d.hit.start : d.hit.end)) void edit("item.trim", { item_id: d.hit.id, edge: d.hit.edge === "in" ? "start" : "end", to: d.t });
        return;
      }
      const delta = d.t - (d.hit.edge === "in" ? d.hit.start : d.hit.end);
      if (delta) void edit("clip.trim", { clip_id: d.hit.id, edge: d.hit.edge!, delta });
    } else if (d.kind === "move" && d.moved) {
      if (d.hit.lane.kind === "main") {
        const { index } = insertIndex(d.t);
        if (index !== d.index && index !== d.index + 1) void edit("clip.move", { clip_id: d.hit.id, index });
      } else {
        const to = d.lane.track!.id;
        const other = to !== d.hit.lane.track!.id;
        if (d.t !== d.hit.start || other) void edit("item.move", { item_id: d.hit.id, start: d.t, ...(other ? { track_id: to } : {}) });
      }
    }
  };
  canvas.addEventListener("pointerup", () => finish(true));
  canvas.addEventListener("pointercancel", () => finish(false));
  canvas.addEventListener("lostpointercapture", () => drag && finish(true));

  // Drops from the media bin: video onto main (insert) or a video track, sound onto an audio track; the end zones
  // make a new track. Sound dropped on main goes to the first audio track, as before tracks existed.
  const dropTarget = (e: DragEvent): Drop | null => {
    const p = project();
    const m = p?.media.find((x) => x.id === dropMedia);
    const lane = laneAt(localY(e));
    if (!m || !lane || lane.kind === "ruler" || isLocked(lane.track?.id)) return null;
    const t = toT(localX(e));
    const sound = m.kind === "audio";
    if (lane.kind === "main") return sound ? { lane, t: snap(t, e.altKey), index: 0 } : { lane, ...insertIndex(t) };
    const ok = lane.kind === "video" || (lane.kind === "newVideo" ? !sound : m.probe.has_audio && m.kind !== "image");
    return ok ? { lane, t: snap(t, e.altKey), index: 0 } : null;
  };
  scroller.addEventListener("dragover", (e) => {
    dropAt = dropTarget(e);
    if (!dropAt) return;
    e.preventDefault();
    e.dataTransfer!.dropEffect = "copy";
    redraw();
  });
  scroller.addEventListener("dragleave", (e) => {
    if (scroller.contains(e.relatedTarget as Node | null)) return;
    dropAt = null;
    redraw();
  });
  scroller.addEventListener("drop", (e) => {
    const at = dropTarget(e);
    const id = dropMedia;
    setDropMedia(null);
    if (!at || !id) return;
    e.preventDefault();
    void dropOn(at, id);
  });
}

async function dropOn(at: Drop, media_id: string): Promise<void> {
  const m = project()?.media.find((x) => x.id === media_id);
  const sound = m?.kind === "audio";
  const { lane } = at;
  if (lane.kind === "main") return void (sound ? edit("music.add", { media_id, start: at.t }) : edit("timeline.insert", { media_id, index: at.index }));
  if (sound && lane.kind === "video") return void edit("music.add", { media_id, start: at.t });
  // ponytail: a new track + its first clip are two undo steps; fold into one core command if people mind.
  const track = lane.track?.id ?? (await addTrack(lane.kind === "newVideo" ? "video" : "audio"));
  if (track && (await edit("item.add", { track_id: track, media_id, start: at.t }))) {
    const items = project()?.timeline.tracks.find((t) => t.id === track)?.items ?? [];
    update({ selection: items.at(-1)?.id ?? null, picked: [] });
  }
}
