// In-memory stand-in for the Rust core, used when the page is not running inside Tauri.
// Same command names, snapshot shape and events as the real core; media is faked from file names.
import { MIN_SIDE, NO_FRAMING } from "../framing";
import { mergeParts } from "../grade";
import { ASPECTS, frameTicks, hasKeys, mainIndexAt, mainStarts, PRESETS, quantize, transitionMax } from "../model";
import type { Backend } from "./commands";
import {
  TICKS_PER_SECOND as S,
  type Anim,
  type ApiError,
  type AspectId,
  type Clip,
  type CommandMap,
  type CommandName,
  type EventMap,
  type Framing,
  type Grade,
  type Item,
  type KeymapId,
  type LookInfo,
  type LutInfo,
  type LutRef,
  type MediaRef,
  type PresetId,
  type Project,
  type Prop,
  type RecentProject,
  type Snapshot,
  type Speed,
  type Ticks,
  type TitleStyle,
  type Track,
  NEUTRAL_GRADE,
} from "./types";

const fail = (code: string, message: string): never => {
  throw { code, message } satisfies ApiError;
};

/** A free-track item plus what the mock keeps beside it: anchor offset, title style, sound gain and fades. */
type MItem = Item & { offset: Ticks; style?: TitleStyle; gain_db: number; fade_in: Ticks; fade_out: Ticks };

/** The core's property ranges (crates/editelier-core/src/anim.rs Prop::range). */
const RANGES: Record<Prop, [number, number]> = { opacity: [0, 1], x: [-10, 10], y: [-10, 10], scale: [0, 20], rotation: [-3600, 3600], volume: [-96, 24] };
const PROP_DEFAULT: Record<Prop, number> = { opacity: 1, x: 0, y: 0, scale: 1, rotation: 0, volume: 0 };
const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

/** Timeline length of a source span at `speed`, rounded up to a frame (as the core). */
function timelineLen(span: Ticks, speed: Speed, f: Ticks): Ticks {
  if (speed.num === speed.den) return span;
  return Math.ceil((span * speed.den) / speed.num / f - 1e-9) * f;
}

/** Recomputes what the core derives: lengths, anchored starts, dropped transitions, and the titles/music views. */
function settle(p: Project): void {
  const tl = p.timeline;
  const f = frameTicks(p.canvas.frame_rate);
  for (const c of tl.main) c.duration = timelineLen(c.source_out - c.source_in, c.speed, f);
  const starts = mainStarts(tl.main);
  const startOf = new Map(tl.main.map((c, i) => [c.id, starts[i]!]));
  for (const tr of tl.tracks) {
    tr.items = tr.items.filter((i) => !i.anchor || startOf.has(i.anchor));
    for (const i of tr.items as MItem[]) {
      if (i.anchor) i.start = startOf.get(i.anchor)! + i.offset;
      i.duration = i.kind === "title" ? i.source_out : timelineLen(i.source_out - i.source_in, i.speed, f);
    }
  }
  tl.main.forEach((c, i) => {
    if (c.out && Math.round(c.out.duration / f) > transitionMax(p, i)) c.out = null;
  });
  const all = tl.tracks.flatMap((t) => t.items as MItem[]);
  tl.titles = all.filter((i) => i.kind === "title").map((i) => ({ id: i.id, start: i.start, duration: i.duration, text: i.text ?? "", style: structuredClone(i.style!) }));
  tl.music = all
    .filter((i) => i.kind === "audio")
    .map((i) => ({ id: i.id, media_id: i.media_id!, start: i.start, source_in: i.source_in, source_out: i.source_out, gain_db: i.gain_db, fade_in: i.fade_in, fade_out: i.fade_out }));
}

function hash(s: string): number {
  let h = 2166136261;
  for (const ch of s) h = Math.imul(h ^ ch.charCodeAt(0), 16777619);
  return h >>> 0;
}

const AUDIO = /\.(mp3|wav|m4a|aac|flac|ogg|opus)$/i;
const IMAGE = /\.(jpe?g|png|webp|heic|heif|avif|tiff?|gif)$/i;

/** A fake probe: duration from the name's hash, 4K / VFR / audio from words and extensions in the name. */
function fakeMedia(path: string, n: number): MediaRef {
  const name = path.split(/[\\/]/).pop() || path;
  const h = hash(name);
  const kind = AUDIO.test(name) ? "audio" : IMAGE.test(name) ? "image" : "video";
  const is4k = /4k|2160/i.test(name);
  const isVfr = /vfr|phone|pxl_|img_/i.test(name);
  const seconds = kind === "audio" ? 60 + (h % 120) : kind === "image" ? 5 : 4 + (h % 17);
  const hue = h % 360;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90"><defs><linearGradient id="g" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue} 45% 35%)"/><stop offset="1" stop-color="hsl(${(hue + 60) % 360} 50% 18%)"/></linearGradient></defs><rect width="160" height="90" fill="url(#g)"/></svg>`;
  return {
    id: `m${n}`,
    path,
    name,
    kind,
    probe: {
      duration: seconds * S,
      width: kind === "audio" ? 0 : is4k ? 3840 : 1920,
      height: kind === "audio" ? 0 : is4k ? 2160 : 1080,
      frame_rate: { num: 30000, den: 1001 },
      is_vfr: isVfr,
      has_video: kind !== "audio",
      has_audio: kind !== "image",
      codec: kind === "audio" ? "aac" : kind === "image" ? "jpeg" : is4k ? "hevc" : "h264",
    },
    proxy: { status: "none" },
    thumbnail: kind === "audio" ? null : `data:image/svg+xml,${encodeURIComponent(svg)}`,
  };
}

/** The 12 built-in looks (crates/editelier-core/looks), with a hue for the placeholder thumbnails (-1 = mono). */
const LOOKS: (LookInfo & { hue: number })[] = [
  { id: "sunlit-film", name: "Sunlit Film", blurb: "Bright retro film, blown sun, hot reds.", hue: 20 },
  { id: "quiet-street", name: "Quiet Street", blurb: "Muted, cool and soft, with autumn accents.", hue: 210 },
  { id: "blue-hour-room", name: "Blue Hour Room", blurb: "Moody night interior in teal light.", hue: 190 },
  { id: "warm-close-up", name: "Warm Close-up", blurb: "Soft golden skin against a cool fill.", hue: 35 },
  { id: "clean-pop", name: "Clean Pop", blurb: "Crisp, bright and colourful, with natural skin.", hue: 320 },
  { id: "golden-hour", name: "Golden Hour", blurb: "Warm sunset glow.", hue: 45 },
  { id: "teal-and-ember", name: "Teal & Ember", blurb: "Classic warm-cool separation, kept restrained.", hue: 175, skin_protect_min: 0.8 },
  { id: "faded-memory", name: "Faded Memory", blurb: "Matte pastel, like a nostalgic print.", hue: 280 },
  { id: "print-classic", name: "Print Classic", blurb: "Rich and dense, with deep shadows.", hue: 10 },
  { id: "neon-night", name: "Neon Night", blurb: "City night in cyan and magenta light.", hue: 300 },
  { id: "silver", name: "Silver", blurb: "Punchy black and white.", hue: -1 },
  { id: "natural", name: "Natural", blurb: "Just fixed: balanced, true colour.", hue: 100 },
];

/** Same checks the core makes on a framing (crates/editelier-core/src/framing.rs validate). */
function checkFraming(f: Framing): Framing {
  const rectOk = (r: unknown) =>
    Array.isArray(r) && r.length === 4 && r.every((v) => typeof v === "number" && Number.isFinite(v)) && r[0] >= 0 && r[1] >= 0 && r[2] >= MIN_SIDE && r[3] >= MIN_SIDE && r[0] + r[2] <= 1 + 1e-4 && r[1] + r[3] <= 1 + 1e-4;
  if (!f || typeof f !== "object") fail("invalid", "That crop isn't valid.");
  const g = { ...structuredClone(NO_FRAMING), ...f };
  if (!rectOk(g.crop)) fail("invalid", "the crop must lie inside the picture and be at least 2 % of it on each side");
  if (!["free", "1:1", "4:5", "9:16", "16:9"].includes(g.aspect)) fail("invalid", "That crop isn't valid.");
  if (typeof g.angle !== "number" || !(g.angle >= -45 && g.angle <= 45)) fail("invalid", "straighten must be between -45 and 45 degrees");
  if (g.pan && (!rectOk(g.pan.from) || !rectOk(g.pan.to))) fail("invalid", "pan and zoom windows must lie inside the crop and be at least 2 % of it");
  return structuredClone(g);
}

/** Same checks the core makes on a grade (strength 0..1.5, skin protect 0..1, fix ranges, known look). */
function checkGrade(g: Partial<Grade>): Grade {
  const inRange = (v: unknown, lo: number, hi: number) => typeof v === "number" && v >= lo && v <= hi;
  const full: Grade = { ...structuredClone(NEUTRAL_GRADE), ...g, fix: { ...NEUTRAL_GRADE.fix, ...g.fix } };
  const ok =
    inRange(full.strength, 0, 1.5) &&
    inRange(full.skin_protect, 0, 1) &&
    inRange(full.fix.exposure, -3, 3) &&
    inRange(full.fix.temp, -1, 1) &&
    inRange(full.fix.tint, -1, 1);
  if (!ok) fail("invalid", "a grade value is out of range");
  if (full.look !== null && !LOOKS.some((l) => l.id === full.look)) fail("invalid", "unknown look");
  return full;
}

/** A coloured gradient placeholder per look, blended from the media's hue by strength (192x108 like the real strip). */
function lookThumb(look: (typeof LOOKS)[number], base: number, strength: number): string {
  const s = Math.min(strength, 1);
  const sat = look.hue < 0 ? 0 : Math.round(30 + 30 * s);
  const hue = look.hue < 0 ? 0 : Math.round(base * (1 - s) + look.hue * s) % 360;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="192" height="108"><defs><linearGradient id="g" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue} ${sat}% 45%)"/><stop offset="1" stop-color="hsl(${(hue + 40) % 360} ${sat}% 15%)"/></linearGradient></defs><rect width="192" height="108" fill="url(#g)"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

const SAMPLE_MEDIA = ["Beach day 4K.mp4", "Phone clip VFR.mp4", "Interview.mp4", "Theme song.mp3"];

export interface MockOptions {
  /** Milliseconds per progress tick for imports, proxies and exports (tests use 0-10). */
  tick?: number;
}

export function createMock({ tick = 120 }: MockOptions = {}): Backend {
  let project: Project | null = null;
  let undoStack: { label: string; project: Project }[] = [];
  let redoStack: { label: string; project: Project }[] = [];
  let nextId = 1;
  const id = (p: string) => `${p}${nextId++}`;
  const saved = new Map<string, Project>();
  const recent: RecentProject[] = [];
  const listeners = new Map<string, Set<(p: unknown) => void>>();
  const jobs = new Map<string, ReturnType<typeof setInterval>>();
  /** The LUT store (D28); hashes are faked from the path. */
  const luts: LutInfo[] = [];
  let playTimer: ReturnType<typeof setInterval> | undefined;
  let playhead: Ticks = 0;
  let playing = false;
  let lastDrag: number | undefined;

  const emit = <K extends keyof EventMap>(event: K, payload: EventMap[K]) =>
    listeners.get(event)?.forEach((cb) => cb(structuredClone(payload)));
  const need = () => project ?? fail("no_project", "No project is open.");
  /** Names of LUTs the project uses that aren't in the store (as the core reports them). */
  const missingLuts = (p: Project): string[] => {
    const grades = [...p.timeline.main.map((c) => c.grade), p.timeline.project_grade];
    const refs = [...p.media.map((m) => m.input_lut), ...grades.map((g) => g?.lut?.file)].filter((r): r is LutRef => !!r);
    return [...new Set(refs.filter((r) => !luts.some((l) => l.hash === r.hash)).map((r) => r.name))].sort();
  };
  /** What a project file would hold (proxies and thumbnails come and go by themselves). */
  const content = () => JSON.stringify({ ...need(), media: need().media.map((m) => m.path) });
  /** `content()` of the project file, or of a new project before its first edit. */
  let onDisk = "";
  const snap = (): Snapshot => {
    const p = structuredClone(need());
    p.missing_luts = missingLuts(p);
    return { saved: content() === onDisk, project: p, undo_label: undoStack.at(-1)?.label ?? null, redo_label: redoStack.at(-1)?.label ?? null };
  };
  const media = (p: Project, mid: string) => p.media.find((m) => m.id === mid) ?? fail("not_found", "That media is no longer in the project.");

  /** Runs one edit on a copy of the project; returns the undo label. */
  function apply<K extends CommandName>(p: Project, name: K, a: CommandMap[K]): string {
    const tl = p.timeline;
    const fr = p.canvas.frame_rate;
    const minLen = frameTicks(fr);
    const floorFrame = (t: Ticks) => Math.floor(t / minLen) * minLen;
    const startOf = (cid: string) => {
      const i = tl.main.findIndex((c) => c.id === cid);
      return i < 0 ? fail("not_found", "That clip is gone.") : mainStarts(tl.main)[i]!;
    };
    const setStart = (i: MItem, s: Ticks) => {
      s = quantize(Math.max(0, s), fr);
      if (i.anchor) i.offset = s - startOf(i.anchor);
      else i.start = s;
    };
    const loc = (iid: string) => {
      for (const tr of tl.tracks) {
        const j = tr.items.findIndex((i) => i.id === iid);
        if (j >= 0) return { tr, j, item: tr.items[j] as MItem };
      }
      return fail("not_found", "That item is no longer in the project.");
    };
    const kindOf = (iid: string, kind: Item["kind"]) => {
      for (const tr of tl.tracks) for (const i of tr.items) if (i.id === iid && i.kind === kind) return i as MItem;
      return null;
    };
    const track = (tid: string) => tl.tracks.find((t) => t.id === tid) ?? fail("not_found", "That track is gone.");
    const newTrack = (kind: Track["kind"], name: string, index = tl.tracks.length): Track => {
      const t: Track = { id: id("tr"), kind, name, mix: { gain_db: 0, pan: 0, mute: false, solo: false }, locked: false, items: [] };
      tl.tracks.splice(index, 0, t);
      return t;
    };
    const anim = (target: string): Anim => (tl.main.find((c) => c.id === target) ?? loc(target).item).anim;
    const mediaEnd = (mid: string) => {
      const m = media(p, mid);
      return m.kind === "image" ? Infinity : floorFrame(m.probe.duration);
    };
    const mediaItem = (tr: Track, mid: string, start: Ticks, anchorIt: boolean): MItem => {
      const m = media(p, mid);
      if (tr.kind === "video" ? m.kind === "audio" : !m.probe.has_audio || m.kind === "image") fail("invalid", tr.kind === "video" ? "Sounds go on audio tracks." : "this media has no audio");
      const s = quantize(Math.max(0, start), fr);
      const under = mainIndexAt(tl.main, mainStarts(tl.main), s);
      const anchor = anchorIt && under >= 0 ? tl.main[under]!.id : null;
      const out = m.kind === "image" ? 5 * S : floorFrame(m.probe.duration);
      return {
        id: id(tr.kind === "video" ? "v" : "a"),
        kind: tr.kind === "video" ? "clip" : "audio",
        start: s,
        duration: out,
        anchor,
        offset: anchor ? s - mainStarts(tl.main)[under]! : 0,
        media_id: mid,
        source_in: 0,
        source_out: out,
        speed: { num: 1, den: 1, keep_pitch: true },
        key_base: 0,
        anim: {},
        text: null,
        framing: tr.kind === "video" ? structuredClone(NO_FRAMING) : null,
        gain_db: 0,
        fade_in: 0,
        fade_out: 0,
      };
    };
    const checkProp = (prop: Prop, v: number) => {
      const [lo, hi] = RANGES[prop] ?? fail("invalid", "unknown property");
      if (typeof v !== "number" || !(v >= lo && v <= hi)) fail("invalid", "that value is out of range for the property");
    };
    const checkEase = (e: unknown) => {
      if (!(typeof e === "string" ? ["hold", "linear", "in", "out", "in_out"].includes(e) : Array.isArray((e as { bezier?: unknown })?.bezier))) fail("invalid", "unknown easing");
    };
    const keysOf = (target: string, prop: Prop) => {
      const pr = anim(target)[prop];
      return pr && "keys" in pr ? pr.keys : fail("invalid", "there is no keyframe there");
    };
    switch (name) {
      case "project.rename": {
        const n = (a as CommandMap["project.rename"]).name.trim();
        if (!n) fail("invalid", "A project needs a name.");
        p.name = n.slice(0, 120);
        return "Rename project";
      }
      case "project.set_canvas": {
        const asp = (a as CommandMap["project.set_canvas"]).aspect;
        p.canvas = structuredClone(ASPECTS[asp].canvas);
        return "Change canvas";
      }
      case "timeline.append":
      case "timeline.insert": {
        const { media_id, index } = a as CommandMap["timeline.insert"];
        const m = media(p, media_id);
        if (m.kind === "audio") {
          const tr = tl.tracks.find((t) => t.kind === "audio") ?? newTrack("audio", "Music");
          tr.items.push(mediaItem(tr, media_id, 0, false));
          return "Add music";
        }
        const clip: Clip = { id: id("c"), media_id, source_in: 0, source_out: floorFrame(m.probe.duration), grade: structuredClone(NEUTRAL_GRADE), duration: 0, speed: { num: 1, den: 1, keep_pitch: true }, anim: {}, out: null, framing: structuredClone(NO_FRAMING) };
        const at = name === "timeline.append" ? tl.main.length : Math.max(0, Math.min(index, tl.main.length));
        tl.main.splice(at, 0, clip);
        if (at > 0) tl.main[at - 1]!.out = null;
        return "Add clip";
      }
      case "clip.split": {
        const { at, clip_id } = a as CommandMap["clip.split"];
        const t = quantize(at, fr);
        const title = clip_id ? kindOf(clip_id, "title") : null;
        if (title) {
          if (t <= title.start || t >= title.start + title.duration) fail("invalid", "Move the playhead over the title to split it.");
          const d = t - title.start;
          const tr = loc(title.id).tr;
          tr.items.push({ ...structuredClone(title), id: id("t"), start: t, offset: title.offset + d, source_out: title.duration - d, key_base: title.key_base + d } as MItem);
          title.source_out = d;
          return "Split title";
        }
        const music = clip_id ? kindOf(clip_id, "audio") : null;
        if (music) {
          const off = t - music.start;
          if (off <= 0 || off >= music.duration) fail("invalid", "Move the playhead over the music to split it.");
          const cut = music.source_in + Math.floor((off * music.speed.num) / music.speed.den);
          loc(music.id).tr.items.push({ ...structuredClone(music), id: id("a"), start: t, offset: music.offset + off, source_in: cut, key_base: cut, fade_in: 0 } as MItem);
          music.source_out = cut;
          music.fade_out = 0;
          return "Split music";
        }
        const starts = mainStarts(tl.main);
        const i = mainIndexAt(tl.main, starts, t);
        const c = tl.main[i];
        if (!c || t === starts[i]) return fail("invalid", "Move the playhead inside a clip to split it.");
        const d = t - starts[i]!;
        const cut = c.source_in + Math.floor((d * c.speed.num) / c.speed.den);
        const right = { ...structuredClone(c), id: id("c"), source_in: cut };
        tl.main.splice(i + 1, 0, right);
        c.source_out = cut;
        c.out = null;
        for (const tr of tl.tracks)
          for (const it of tr.items as MItem[])
            if (it.anchor === c.id && it.offset >= d) {
              it.anchor = right.id;
              it.offset -= d;
            }
        return "Split clip";
      }
      case "clip.ripple_trim": {
        const { at, edge } = a as CommandMap["clip.ripple_trim"];
        const t = quantize(at, fr);
        const starts = mainStarts(tl.main);
        const i = mainIndexAt(tl.main, starts, t);
        const c = tl.main[i];
        if (!c || t === starts[i]) return fail("invalid", "Move the playhead inside a clip to trim it.");
        const d = Math.floor(((t - starts[i]!) * c.speed.num) / c.speed.den);
        if (edge === "start") c.source_in += d;
        else c.source_out = c.source_in + d;
        return edge === "start" ? "Trim start" : "Trim end";
      }
      case "clip.trim": {
        const { clip_id, edge, delta } = a as CommandMap["clip.trim"];
        let d = quantize(delta, fr);
        const music = kindOf(clip_id, "audio");
        const c = tl.main.find((x) => x.id === clip_id) ?? music;
        if (c) {
          if (!music) d = Math.floor((d * c.speed.num) / c.speed.den);
          const dur = media(p, c.media_id!).probe.duration;
          if (edge === "in") {
            // Music keeps its place on the timeline, so its start moves with the in point (never before zero).
            const v = Math.max(music ? Math.max(0, music.source_in - music.start) : 0, Math.min(c.source_out - minLen, c.source_in + d));
            if (music) setStart(music, music.start + v - music.source_in);
            c.source_in = v;
          } else c.source_out = Math.min(floorFrame(dur), Math.max(c.source_in + minLen, c.source_out + d));
          return "Trim";
        }
        const tc = kindOf(clip_id, "title") ?? fail("not_found", "That clip is gone.");
        if (edge === "in") {
          const v = Math.max(-tc.start, Math.min(tc.duration - minLen, d));
          setStart(tc, tc.start + v);
          tc.source_out -= v;
          tc.key_base += v;
        } else tc.source_out = Math.max(minLen, tc.duration + d);
        return "Trim";
      }
      case "clip.delete": {
        const cid = (a as CommandMap["clip.delete"]).clip_id;
        const i = tl.main.findIndex((c) => c.id === cid);
        if (i >= 0) {
          tl.main.splice(i, 1);
          if (i > 0) tl.main[i - 1]!.out = null;
          return "Delete";
        }
        const { tr, j } = loc(cid);
        tr.items.splice(j, 1);
        return "Delete";
      }
      case "clip.move": {
        const { clip_id, index } = a as CommandMap["clip.move"];
        const i = tl.main.findIndex((c) => c.id === clip_id);
        if (i < 0) fail("not_found", "That clip is gone.");
        if (i > 0) tl.main[i - 1]!.out = null;
        const [c] = tl.main.splice(i, 1);
        c!.out = null;
        const to = Math.max(0, Math.min(index > i ? index - 1 : index, tl.main.length));
        tl.main.splice(to, 0, c!);
        if (to > 0) tl.main[to - 1]!.out = null;
        return "Move clip";
      }
      case "title.add": {
        const { start, duration, text } = a as CommandMap["title.add"];
        const tr = [...tl.tracks].reverse().find((t) => t.kind === "video" && (t.name === "Titles" || t.items.some((i) => i.kind === "title"))) ?? newTrack("video", "Titles");
        const len = Math.max(minLen, quantize(duration, fr));
        tr.items.push({
          id: id("t"),
          kind: "title",
          start: quantize(Math.max(0, start), fr),
          duration: len,
          anchor: null,
          offset: 0,
          media_id: null,
          source_in: 0,
          source_out: len,
          speed: { num: 1, den: 1, keep_pitch: true },
          key_base: 0,
          anim: {},
          text: text.slice(0, 500),
          style: { font: "Space Grotesk", size: 72, color: "#ffffff", position: "lower-third" },
          gain_db: 0,
          fade_in: 0,
          fade_out: 0,
        } as MItem);
        return "Add title";
      }
      case "title.update": {
        const u = a as CommandMap["title.update"];
        const c = kindOf(u.id, "title") ?? fail("not_found", "That title is gone.");
        if (u.start !== undefined) setStart(c, u.start);
        if (u.text !== undefined) c.text = u.text.slice(0, 500);
        if (u.style) Object.assign(c.style!, u.style);
        return "Edit title";
      }
      case "music.add": {
        const { media_id, start } = a as CommandMap["music.add"];
        const m = media(p, media_id);
        if (!m.probe.has_audio) fail("no_audio", "That file has no sound to use as music.");
        const tr = tl.tracks.find((t) => t.kind === "audio") ?? newTrack("audio", "Music");
        tr.items.push(mediaItem(tr, media_id, start, false));
        return "Add music";
      }
      case "music.update": {
        const u = a as CommandMap["music.update"];
        const c = kindOf(u.id, "audio") ?? fail("not_found", "That music is gone.");
        const len = c.duration;
        if (u.start !== undefined) setStart(c, u.start);
        if (u.gain_db !== undefined) c.gain_db = Math.max(-60, Math.min(12, u.gain_db));
        if (u.fade_in !== undefined) c.fade_in = Math.max(0, Math.min(len, u.fade_in));
        if (u.fade_out !== undefined) c.fade_out = Math.max(0, Math.min(len - c.fade_in, u.fade_out));
        return u.start !== undefined ? "Move music" : "Music volume and fades";
      }
      case "grade.set": {
        const { clip_ids, grade, parts = "all" } = a as CommandMap["grade.set"];
        if (!clip_ids.length) fail("invalid", "pick at least one clip to grade");
        const g = checkGrade(grade);
        for (const cid of clip_ids) {
          const c = tl.main.find((x) => x.id === cid) ?? fail("not_found", "That clip is gone.");
          c.grade = mergeParts(c.grade, g, parts);
        }
        return "Grade";
      }
      case "grade.set_project": {
        const { grade } = a as CommandMap["grade.set_project"];
        tl.project_grade = grade === null ? null : checkGrade(grade);
        return "Project look";
      }
      case "grade.apply_to_all": {
        const { from } = a as CommandMap["grade.apply_to_all"];
        const src = tl.main.find((x) => x.id === from) ?? fail("not_found", "That clip is gone.");
        for (const c of tl.main) c.grade = structuredClone(src.grade);
        return "Apply grade to all";
      }
      case "media.set_apple_log": {
        const { media_id, on } = a as CommandMap["media.set_apple_log"];
        const m = media(p, media_id);
        if (m.kind !== "video") fail("invalid", "only video can be Apple Log");
        if (typeof on !== "boolean") fail("invalid", "on is true or false");
        m.apple_log = on;
        return "Source is Apple Log";
      }
      case "media.set_input_lut": {
        const { media_id, lut } = a as CommandMap["media.set_input_lut"];
        const m = media(p, media_id);
        if (m.kind === "audio") fail("invalid", "sound has no picture for a LUT");
        if (lut !== null && !(typeof lut === "object" && /^[0-9a-f]{64}$/.test(lut.hash) && typeof lut.name === "string" && lut.name.trim() && !/[\\/]/.test(lut.name)))
          fail("invalid", "that LUT reference isn't valid");
        m.input_lut = lut ? { hash: lut.hash, name: lut.name } : null;
        return "Camera LUT";
      }
      case "track.add": {
        const { kind, index, name: n } = a as CommandMap["track.add"];
        if (kind !== "video" && kind !== "audio") fail("invalid", "kind is video or audio");
        if (index !== undefined && !(index >= 0 && index <= tl.tracks.length)) fail("invalid", "track index is past the end of the list");
        const count = tl.tracks.filter((t) => t.kind === kind).length + 1;
        newTrack(kind, n?.trim().slice(0, 60) || `${kind === "video" ? "Video" : "Audio"} ${count}`, index);
        return "Add track";
      }
      case "track.remove": {
        const tr = track((a as CommandMap["track.remove"]).track_id);
        tl.tracks.splice(tl.tracks.indexOf(tr), 1);
        return "Remove track";
      }
      case "track.move": {
        const { track_id, index } = a as CommandMap["track.move"];
        const tr = track(track_id);
        if (!(index >= 0 && index < tl.tracks.length)) fail("invalid", "track index is past the end of the list");
        tl.tracks.splice(tl.tracks.indexOf(tr), 1);
        tl.tracks.splice(index, 0, tr);
        return "Move track";
      }
      case "track.set_lock": {
        const { track_id, locked } = a as CommandMap["track.set_lock"];
        if (typeof locked !== "boolean") fail("invalid", "locked is true or false");
        track(track_id).locked = locked;
        return "Track lock";
      }
      case "item.add": {
        const { track_id, media_id, start, anchor = true } = a as CommandMap["item.add"];
        const tr = track(track_id);
        tr.items.push(mediaItem(tr, media_id, start, anchor));
        return "Add clip";
      }
      case "item.move": {
        const { item_id, start, track_id } = a as CommandMap["item.move"];
        const { tr, j, item } = loc(item_id);
        const to = track_id ? track(track_id) : tr;
        if (to.kind !== tr.kind) fail("invalid", "items can only move between tracks of the same kind");
        setStart(item, start);
        if (to !== tr) {
          tr.items.splice(j, 1);
          to.items.push(item);
        }
        return "Move clip";
      }
      case "item.trim": {
        const { item_id, edge, to } = a as CommandMap["item.trim"];
        const { item } = loc(item_id);
        const t = quantize(to, fr);
        const end = item.start + item.duration;
        if (edge === "start") {
          if (t > end - minLen || t < 0) fail("invalid", "an item must stay at least one frame");
          const d = t - item.start;
          if (item.kind === "title") {
            item.source_out -= d;
            item.key_base += d;
          } else {
            const v = item.source_in + Math.floor((d * item.speed.num) / item.speed.den);
            if (v < 0 || v >= item.source_out) fail("invalid", "there is no more footage before the in point");
            item.source_in = item.key_base = v;
          }
          setStart(item, t);
        } else {
          if (t < item.start + minLen) fail("invalid", "an item must stay at least one frame");
          const l = t - item.start;
          if (item.kind === "title") item.source_out = l;
          else item.source_out = Math.min(item.source_in + Math.floor((l * item.speed.num) / item.speed.den), mediaEnd(item.media_id!));
        }
        return "Trim";
      }
      case "item.remove": {
        const { tr, j } = loc((a as CommandMap["item.remove"]).item_id);
        tr.items.splice(j, 1);
        return "Delete";
      }
      case "item.anchor": {
        const { item_id, clip_id } = a as CommandMap["item.anchor"];
        const { item } = loc(item_id);
        const under = tl.main[mainIndexAt(tl.main, mainStarts(tl.main), item.start)];
        const cid = clip_id ?? under?.id ?? fail("invalid", "There is no main clip under this item to link it to.");
        item.offset = item.start - startOf(cid);
        item.anchor = cid;
        return "Link to main clip";
      }
      case "item.unanchor": {
        const { item } = loc((a as CommandMap["item.unanchor"]).item_id);
        item.anchor = null;
        return "Unlink from main clip";
      }
      case "param.set": {
        const { target, prop, v } = a as CommandMap["param.set"];
        checkProp(prop, v);
        const an = anim(target);
        if (hasKeys(an, prop)) fail("invalid", "this property has keyframes; set a keyframe instead");
        if (v === PROP_DEFAULT[prop]) delete an[prop];
        else an[prop] = { fixed: v };
        return "Transform";
      }
      case "key.set": {
        const { target, prop, t, v, ease } = a as CommandMap["key.set"];
        checkProp(prop, v);
        if (ease !== undefined) checkEase(ease);
        const an = anim(target);
        const at = quantize(t, fr);
        const pr = an[prop];
        const keys = pr && "keys" in pr ? pr.keys : [];
        an[prop] = { keys };
        const old = keys.find((k) => k.t === at);
        if (old) {
          old.v = v;
          if (ease !== undefined) old.ease = ease;
        } else {
          keys.push({ t: at, v, ease: ease ?? "linear" });
          keys.sort((x, y) => x.t - y.t);
        }
        return "Keyframe";
      }
      case "key.remove": {
        const { target, prop, t } = a as CommandMap["key.remove"];
        const keys = keysOf(target, prop);
        const i = keys.findIndex((k) => k.t === quantize(t, fr));
        if (i < 0) fail("invalid", "there is no keyframe there");
        const [k] = keys.splice(i, 1);
        const an = anim(target);
        if (!keys.length) {
          if (k!.v === PROP_DEFAULT[prop]) delete an[prop];
          else an[prop] = { fixed: k!.v };
        }
        return "Remove keyframe";
      }
      case "key.ease": {
        const { target, prop, t, ease } = a as CommandMap["key.ease"];
        checkEase(ease);
        const k = keysOf(target, prop).find((x) => x.t === quantize(t, fr)) ?? fail("invalid", "there is no keyframe there");
        k.ease = ease;
        return "Keyframe easing";
      }
      case "transition.set": {
        const { clip_id, transition } = a as CommandMap["transition.set"];
        const i = tl.main.findIndex((c) => c.id === clip_id);
        if (i < 0) fail("not_found", "That clip is gone.");
        if (transition) {
          if (!["dissolve", "dip_black", "dip_white", "wipe_left", "wipe_right"].includes(transition.kind)) fail("invalid", "That transition isn't valid.");
          const n = Math.round(transition.duration / minLen);
          if (n < 1) fail("invalid", "a transition is at least one frame long");
          settle(p);
          if (n > transitionMax(p, i)) fail("invalid", "not enough footage around the cut for that transition");
          tl.main[i]!.out = { kind: transition.kind, duration: n * minLen, ease: transition.ease ?? "linear" };
        } else tl.main[i]!.out = null;
        return "Transition";
      }
      case "speed.set": {
        const { id: target, num, den, keep_pitch } = a as CommandMap["speed.set"];
        const ok = (v: number) => Number.isInteger(v) && v >= 1 && v <= 100;
        if (!ok(num) || !ok(den) || num * 10 < den || num > den * 10) fail("invalid", "speed must be between 0.1x and 10x");
        if (typeof keep_pitch !== "boolean") fail("invalid", "keep_pitch is true or false");
        const g = gcd(num, den);
        const c = tl.main.find((x) => x.id === target) ?? loc(target).item;
        if ("kind" in c && c.kind === "title") fail("invalid", "titles have no speed");
        c.speed = { num: num / g, den: den / g, keep_pitch };
        return "Speed";
      }
      case "mix.set": {
        const { track_id, mix } = a as CommandMap["mix.set"];
        if (!(mix.gain_db >= -96 && mix.gain_db <= 24) || !(mix.pan >= -1 && mix.pan <= 1)) fail("invalid", "gain must be -96 to +24 dB and pan -1 (left) to 1 (right)");
        const m = { gain_db: mix.gain_db, pan: mix.pan, mute: !!mix.mute, solo: !!mix.solo };
        if (track_id === null) tl.main_mix = m;
        else track(track_id).mix = m;
        return "Mixer";
      }
      case "framing.set": {
        const { clip_id, framing } = a as CommandMap["framing.set"];
        const f = checkFraming(framing);
        const c = tl.main.find((x) => x.id === clip_id);
        if (c) c.framing = f;
        else {
          const it = loc(clip_id).item;
          if (it.kind !== "clip") fail("invalid", "only video clips and photos can be cropped");
          it.framing = f;
        }
        return "Crop and straighten";
      }
      case "mix.master": {
        const { gain_db } = a as CommandMap["mix.master"];
        if (!(gain_db >= -96 && gain_db <= 24)) fail("invalid", "gain must be between -96 dB and +24 dB");
        tl.master_gain_db = gain_db;
        return "Master volume";
      }
      default:
        return fail("unknown_command", `Unknown command ${String(name)}.`);
    }
  }

  function runCommand(name: CommandName, args: Record<string, unknown>): Snapshot {
    const p = need();
    if (name === "history.undo" || name === "history.redo") {
      const [from, to] = name === "history.undo" ? [undoStack, redoStack] : [redoStack, undoStack];
      const step = from.pop();
      if (!step) fail("nothing_to_" + name.slice(8), `Nothing to ${name.slice(8)}.`);
      to.push({ label: step!.label, project: p });
      project = step!.project;
      return snap();
    }
    const next = structuredClone(p);
    const label = apply(next, name, args as never);
    settle(next);
    // Same drag number as the last edit = one gesture, one undo step (as the core coalesces).
    const drag = typeof args.drag === "number" ? args.drag : undefined;
    if (drag === undefined || drag !== lastDrag || !undoStack.length) undoStack.push({ label, project: p });
    lastDrag = drag;
    redoStack = [];
    project = next;
    setTimeout(() => emit("autosaved", { at: new Date().toISOString() }), tick);
    return snap();
  }

  function startProxy(m: MediaRef) {
    let pct = 0;
    const t = setInterval(() => {
      pct = Math.min(100, pct + 20);
      const proxy = pct < 100 ? ({ status: "building", progress: pct } as const) : ({ status: "ready" } as const);
      const live = project?.media.find((x) => x.id === m.id);
      if (live) live.proxy = proxy;
      emit("proxy-progress", { media_id: m.id, proxy });
      if (pct >= 100) clearInterval(t);
    }, tick);
  }

  // The window's X, for tests: the shell asks only when there is something to lose.
  globalThis.addEventListener?.("editelier:mock-close", () => {
    const ask = { unsaved: !!project && content() !== onDisk, exporting: jobs.size > 0 };
    if (ask.unsaved || ask.exporting) emit("close-requested", ask);
  });

  const handlers: Record<string, (a: Record<string, unknown>) => unknown> = {
    project_new(a) {
      const asp = (a.aspect as AspectId) in ASPECTS ? (a.aspect as AspectId) : "16:9";
      const preset = (a.exportPreset as PresetId) in PRESETS ? (a.exportPreset as PresetId) : ASPECTS[asp].preset;
      project = {
        id: id("p"),
        name: String(a.name || "Untitled project").slice(0, 120),
        path: null,
        canvas: structuredClone(ASPECTS[asp].canvas),
        export_preset: preset,
        keymap: (a.keymap as KeymapId) ?? "editelier",
        media: [],
        timeline: { main: [], titles: [], music: [], tracks: [], main_mix: { gain_db: 0, pan: 0, mute: false, solo: false }, master_gain_db: 0, project_grade: null },
      };
      undoStack = [];
      redoStack = [];
      onDisk = content();
      return snap();
    },
    project_open(a) {
      const p = saved.get(String(a.path)) ?? fail("not_found", "That project file was moved or deleted.");
      project = structuredClone(p);
      undoStack = [];
      redoStack = [];
      onDisk = content();
      return snap();
    },
    project_save(a) {
      const p = need();
      p.path = (a.path as string | null) ?? p.path ?? `${p.name}.editelier`;
      saved.set(p.path, structuredClone(p));
      onDisk = content();
      const i = recent.findIndex((r) => r.path === p.path);
      if (i >= 0) recent.splice(i, 1);
      recent.unshift({ name: p.name, path: p.path, modified: new Date().toISOString() });
      return snap();
    },
    close_answer(a) {
      if (a.answer === "save") handlers.project_save!({});
      document.documentElement.dataset.closed = String(a.answer); // no window to close in a browser
      return null;
    },
    recent_projects: () => structuredClone(recent),
    // Tests put a slow recovery here: `mockRecover = <milliseconds>`.
    async project_recover() {
      const ms = (globalThis as { mockRecover?: number }).mockRecover;
      if (!ms) return null;
      await new Promise((r) => setTimeout(r, ms));
      return { snapshot: handlers.project_new!({ name: "Recovered trip" }), at: new Date().toISOString() };
    },
    run_command: (a) => runCommand(a.name as CommandName, (a.args ?? {}) as Record<string, unknown>),
    import_media(a) {
      const p = need();
      const all = (a.paths as string[]).filter((x) => typeof x === "string" && x.length > 0);
      if (!all.length) fail("invalid", "Nothing to import.");
      const paths = all.filter((x) => !/[.]txt$/i.test(x));
      const failed = all.filter((x) => !paths.includes(x)).map((x) => `${x}: Editelier can't open this kind of file.`);
      if (!paths.length) fail("unsupported_codec", failed[0]!);
      paths.forEach((path, i) => {
        const m = fakeMedia(path, nextId++);
        p.media.push(m);
        emit("import-progress", { done: i + 1, total: paths.length, name: m.name });
        if (m.kind === "video" && (m.probe.width > 1920 || m.probe.is_vfr)) {
          m.proxy = { status: "building", progress: 0 };
          startProxy(m);
        }
      });
      return { ...snap(), failed };
    },
    // Tests put their own picks here: `mockPicks = [paths]`.
    dialog_open_media: () => [...((globalThis as { mockPicks?: string[] }).mockPicks ?? SAMPLE_MEDIA)],
    dialog_open_project: () => recent[0]?.path ?? null,
    dialog_open_lut: () => "C:\\LUTs\\Teal Log to 709.cube",
    lut_import(a) {
      const path = String(a.path ?? "");
      if (!/[.]cube$/i.test(path)) fail("invalid", "Pick a .cube LUT file.");
      const h = hash(path).toString(16).padStart(8, "0").repeat(8);
      const name = (path.split(/[\\/]/).pop() ?? "LUT").replace(/[.]cube$/i, "").slice(0, 120) || "LUT";
      const have = luts.find((l) => l.hash === h);
      if (have) return { ...have };
      const info: LutInfo = { hash: h, name, kind: /log/i.test(name) ? "input" : "creative-capable", size: 33, bytes: 1_000_000 };
      luts.push(info);
      return { ...info };
    },
    lut_list: () => luts.map((l) => ({ ...l })),
    look_export: () => true,
    look_import: () => ({ name: "Golden walk", grade: { ...structuredClone(NEUTRAL_GRADE), look: "golden-hour", strength: 0.8 } }),
    lut_remove(a) {
      const i = luts.findIndex((l) => l.hash === a.hash);
      if (i < 0) fail("not_found", "That LUT isn't in your LUTs.");
      luts.splice(i, 1);
      return project ? snap() : null;
    },

    dialog_pick_folder: () => "Videos\\Editelier",
    export_encoder: () => ({ label: "Auto: software H.264 (browser preview)", hardware: false }),
    export_start(a) {
      const p = need();
      if (!p.timeline.main.length && !p.timeline.titles.length) fail("empty_timeline", "Add a clip to the timeline before exporting.");
      if (!((a.preset as PresetId) in PRESETS)) fail("invalid", "Unknown export preset.");
      const path = String(a.path);
      const job = id("job");
      let pct = 0;
      jobs.set(
        job,
        setInterval(() => {
          pct += 10;
          emit("export-progress", { job, progress: Math.min(pct, 100) });
          if (pct >= 100) {
            clearInterval(jobs.get(job));
            jobs.delete(job);
            emit("export-done", { job, path });
          }
        }, tick),
      );
      return job;
    },
    export_cancel(a) {
      clearInterval(jobs.get(String(a.job)));
      jobs.delete(String(a.job));
    },
    export_still(a) {
      const p = need();
      const path = String(a.path ?? "");
      if (!/^[^<>:"|?*]+[.](jpe?g|png)$/i.test(path.split(/[\\/]/).pop() ?? "")) fail("invalid", "Stills are .jpg or .png files with a plain name.");
      if (a.quality != null && !(Number.isInteger(a.quality) && (a.quality as number) >= 1 && (a.quality as number) <= 100)) fail("invalid", "JPEG quality is 1 to 100.");
      if (a.clip != null && !p.timeline.main.some((c) => c.id === a.clip) && !p.timeline.tracks.some((t) => t.items.some((i) => i.id === a.clip))) fail("not_found", "That clip is gone.");
      return path;
    },
    export_carousel(a) {
      const p = need();
      const path = String(a.path ?? "");
      const m = /^(.*?)[.](jpe?g|png)$/i.exec(path);
      if (!m) fail("invalid", "Stills are .jpg or .png files with a plain name.");
      const stills = p.timeline.main.filter((c) => media(p, c.media_id).kind === "image").length;
      let n = 0;
      if (a.mode === "stills" && a.slides == null && a.clip == null) n = stills || fail("invalid", "Put some photos on the timeline first.");
      else if (a.mode === "panorama" && Number.isInteger(a.slides) && (a.slides as number) >= 2 && (a.slides as number) <= 20 && typeof a.clip === "string") n = a.slides as number;
      else fail("invalid", "A panorama needs a photo and 2 to 20 slides.");
      if (n > 20) fail("invalid", "A carousel takes at most 20 photos.");
      return Array.from({ length: n }, (_, i) => `${m![1]}-${String(i + 1).padStart(2, "0")}.${m![2]}`);
    },
    framing_source(a) {
      const p = need();
      const c = p.timeline.main.find((x) => x.id === a.clip);
      const it = p.timeline.tracks.flatMap((t) => t.items).find((i) => i.id === a.clip && i.kind === "clip");
      const m = media(p, c?.media_id ?? it?.media_id ?? fail("not_found", "That clip is gone."));
      if (a.at != null && !Number.isFinite(a.at)) fail("invalid", "That is not a time.");
      return { url: m.thumbnail ?? "", width: m.probe.width, height: m.probe.height };
    },
    reveal_path: () => undefined,
    looks_list: () => LOOKS.map(({ id, name, blurb, skin_protect_min }) => ({ id, name, blurb, skin_protect_min: skin_protect_min ?? null })),
    grade_thumbnails(a) {
      const p = need();
      const c = p.timeline.main.find((x) => x.id === a.clip) ?? fail("not_found", "That clip is gone.");
      if (a.at != null && !Number.isFinite(a.at)) fail("invalid", "That is not a time.");
      const g = c.grade.look === null && p.timeline.project_grade ? p.timeline.project_grade : c.grade;
      const base = hash(media(p, c.media_id).name) % 360;
      return [...LOOKS.map((l) => lookThumb(l, base, g.strength)), lookThumb({ ...LOOKS[0]!, hue: base }, base, 0)];
    },
    grade_auto_fix(a) {
      const p = need();
      const c = p.timeline.main.find((x) => x.id === a.clip) ?? fail("not_found", "That clip is gone.");
      if (a.at != null && !Number.isFinite(a.at)) fail("invalid", "That is not a time.");
      // A stable fake estimate from the media name (the real one reads the frame).
      const h = hash(media(p, c.media_id).name);
      return { exposure: ((h % 9) - 2) / 10, temp: -((h >> 4) % 20) / 100, tint: ((h >> 8) % 7) / 100 };
    },
    preview_show_skin_mask(a) {
      if (typeof a.on !== "boolean") fail("invalid", "on is true or false");
    },
    preview_scope(a) {
      if (!["off", "waveform", "parade", "histogram", "vectorscope"].includes(a.kind as string)) fail("invalid", "Scopes are off, waveform, parade, histogram or vectorscope.");
    },
    preview_before_after(a) {
      const x = a.x ?? null;
      if (a.mode === "split") {
        if (x !== null && !(typeof x === "number" && x >= 0 && x <= 1)) fail("invalid", "The split must be between 0 and 1.");
      } else if ((a.mode !== "off" && a.mode !== "full") || x !== null) fail("invalid", "Before/after is off, full or split.");
    },
    transport_seek(a) {
      playhead = Math.max(0, Number(a.ticks) || 0);
    },
    mixer_meters() {
      // A steady fake programme while playing (strip gain and mute applied), silence when stopped.
      const tl = need().timeline;
      const silent = { momentary: -120, short_term: -120, true_peak: -120 };
      const level = (g: number, on: boolean) => (playing && on ? { momentary: -18 + g, short_term: -19 + g, true_peak: -6 + g } : silent);
      const solo = tl.main_mix.solo || tl.tracks.some((t) => t.mix.solo);
      const live = (m: { mute: boolean; solo: boolean }) => !m.mute && (!solo || m.solo);
      const strips = [{ track: null, level: level(tl.main_mix.gain_db, live(tl.main_mix) && tl.main.length > 0) }, ...tl.tracks.map((t) => ({ track: t.id, level: level(t.mix.gain_db, live(t.mix) && t.items.length > 0) }))];
      return { master: level(tl.master_gain_db, strips.some((s) => s.level.momentary > -120)), strips };
    },
    transport_play(a) {
      clearInterval(playTimer);
      const rate = Number(a.rate) || 0;
      playing = rate !== 0;
      if (!rate) return emit("playhead", { ticks: playhead, playing: false });
      const step = 1000 / 30;
      playTimer = setInterval(() => {
        playhead = Math.max(0, playhead + (rate * step * S) / 1000);
        emit("playhead", { ticks: playhead, playing: playhead > 0 || rate > 0 });
        if (playhead === 0 && rate < 0) clearInterval(playTimer);
      }, step);
    },
  };

  return {
    async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
      const h = handlers[cmd] ?? fail("unknown_command", `Unknown command ${cmd}.`);
      return h(args) as T;
    },
    async listen(event, cb) {
      const set = listeners.get(event) ?? new Set();
      listeners.set(event, set);
      set.add(cb as (p: unknown) => void);
      return () => set.delete(cb as (p: unknown) => void);
    },
  };
}
