// Mirrors the Rust core model (crates/core, serde snake_case). Times are integer ticks (D2, D4).
// ponytail: ticks travel as JS numbers, exact up to 2^53 ticks (about 9.8 h of timeline); switch to string/BigInt if projects get longer.

export const TICKS_PER_SECOND = 254_016_000_000;
export type Ticks = number;

export interface Rational {
  num: number;
  den: number;
}

export type AspectId = "16:9" | "9:16" | "1:1" | "4:5";
export type KeymapId = "editelier" | "premiere" | "resolve";
export type PresetId = "youtube-1080" | "youtube-4k" | "tiktok" | "instagram-reel" | "instagram-45" | "master" | "youtube-av1" | "master-av1" | "broadcast";

export interface Canvas {
  aspect: AspectId;
  width: number;
  height: number;
  frame_rate: Rational;
}

export interface Probe {
  duration: Ticks;
  width: number;
  height: number;
  frame_rate: Rational;
  is_vfr: boolean;
  has_video: boolean;
  has_audio: boolean;
  codec: string;
}

export type ProxyState =
  | { status: "none" }
  | { status: "building"; progress: number }
  | { status: "ready" }
  | { status: "failed"; error: string };

export interface MediaRef {
  id: string;
  path: string;
  name: string;
  kind: "video" | "audio" | "image";
  probe: Probe;
  proxy: ProxyState;
  /** URL the webview can load (Tauri asset protocol, or data: in the mock). */
  thumbnail: string | null;
  /** Missing, unreadable or not on a local drive (project paths never reach network shares). */
  offline?: boolean;
  /** Decoded as Apple Log (detected on import or set in the Inspector). */
  apple_log?: boolean;
  /** Camera LUT (input, D28): runs first, its output read as Rec.709. */
  input_lut?: LutRef | null;
}

// ---- colour grade (D24, crates/editelier-core/src/grade.rs) ----

/** Per-clip correction before the look: exposure in EV (-3..3), temp / tint -1..1. */
export interface Fix {
  exposure: number;
  temp: number;
  tint: number;
}

/** Film layer; amounts 0..1, halation_radius 0.25..4, grain_size 0.5..4, matte = bar aspect 1..3 or null. */
export interface Film {
  halation: number;
  halation_radius: number;
  bloom: number;
  grain: number;
  grain_size: number;
  vignette: number;
  matte: number | null;
}

/** A clip's (or the project's) grade. A clip with no look and a neutral fix follows the project grade. */
export interface Grade {
  fix: Fix;
  /** Look id from `looks_list`, or null for none. */
  look: string | null;
  /** 0..1.5 (the UI shows 0-150 %). */
  strength: number;
  /** null = the look's own film. */
  film: Film | null;
  /** 0..1, default 0.7 (some looks raise their own floor). */
  skin_protect: number;
  /** Absent = neutral (D28). */
  wheels?: Wheels;
  curves?: Curves;
  /** Creative LUT after the tone curve; absent/null = none. */
  lut?: GradeLut | null;
}
export type GradeParts = "all" | "fix" | "look" | "film" | "wheels" | "curves" | "lut";

export type Rgb = [number, number, number];

/** Colour wheels as [r, g, b] deltas, all zero = neutral. lift/gamma/offset/shadow/mid/high -1..1, gain -2..2. Absent fields = zero. */
export interface Wheels {
  lift?: Rgb;
  gamma?: Rgb;
  gain?: Rgb;
  offset?: Rgb;
  shadow?: Rgb;
  mid?: Rgb;
  high?: Rgb;
}

/**
 * Control points [x, y], x strictly increasing (gap >= 1/1000 of the domain), at most 32; empty = neutral.
 * Tone (r/g/b/luma): x, y 0..1. Hue curves: x degrees 0..<360 (periodic); hue_hue y -180..180 degrees,
 * hue_sat y 0..2, hue_lum y -1..1. lum_sat: x 0..1, y 0..2. `flat` = zero slope at every point.
 */
export interface Curve {
  points?: [number, number][];
  flat?: boolean;
}

export interface Curves {
  r?: Curve;
  g?: Curve;
  b?: Curve;
  luma?: Curve;
  hue_hue?: Curve;
  hue_sat?: Curve;
  hue_lum?: Curve;
  lum_sat?: Curve;
}

/** An imported LUT by content: lowercase hex SHA-256 + display name (never a path). */
export interface LutRef {
  hash: string;
  name: string;
}

/** A `.editelier-look` file as `look_import` returns it (its LUT already in the store). */
export interface LoadedLook {
  name: string;
  grade: Grade;
}

/** strength 0..1.5, default 1. */
export interface GradeLut {
  file: LutRef;
  strength?: number;
}

/** A LUT in the app's store (lut_import / lut_list). `kind` is a hint: "input" looks made for camera log. */
export interface LutInfo {
  hash: string;
  name: string;
  kind: "input" | "creative-capable";
  /** Table size: 3D edge (e.g. 33), or the 1D length. */
  size: number;
  bytes: number;
}

export const NEUTRAL_GRADE: Grade = { fix: { exposure: 0, temp: 0, tint: 0 }, look: null, strength: 1, film: null, skin_protect: 0.7 };

export interface LookInfo {
  id: string;
  name: string;
  blurb: string;
  /** Skin protect never goes below this while the look is on (null = no floor). */
  skin_protect_min?: number | null;
}

/** Viewer before/after: whole frame ungraded, or a split at `x` (0..1 of the width, default 0.5). */
export type BeforeAfter = { mode: "off" } | { mode: "full" } | { mode: "split"; x?: number };

// ---- photos: crop, straighten, pan/zoom (D27, crates/editelier-core/src/framing.rs) ----

/** Crop aspect preset: "free" keeps the crop as drawn, the others take the largest centred rect of that shape in it. */
export type CropAspect = "free" | "1:1" | "4:5" | "9:16" | "16:9";
/** `[x, y, w, h]` in 0..1 of the parent, top-left origin; sides at least 0.02. */
export type Rect = [number, number, number, number];
/** Slow pan/zoom: the shown window moves from `from` to `to` (both inside the crop) over the clip. */
export interface PanZoom {
  from: Rect;
  to: Rect;
  ease: Ease;
}
export interface Framing {
  /** In the straightened picture. */
  crop: Rect;
  aspect: CropAspect;
  /** Straighten, degrees clockwise, -45..45. */
  angle: number;
  pan: PanZoom | null;
}
/** The crop editor's picture: the clip's graded frame without framing (PNG data URL), and the upright source size. */
export interface FramingSource {
  url: string;
  width: number;
  height: number;
}
/** Carousel: one slide per photo on the timeline, or one wide photo split into seamless slides. */
export type CarouselMode = "stills" | "panorama";

// ---- multi-track (D26, crates/editelier-core/src/{model,anim}.rs) ----

/** Constant speed num/den (2/1 = twice as fast). */
export interface Speed {
  num: number;
  den: number;
  keep_pitch: boolean;
}
/** Animatable properties: x/y offsets in canvas widths/heights, scale (1 = fitted), rotation in degrees, opacity 0..1, volume in dB. */
export type Prop = "opacity" | "x" | "y" | "scale" | "rotation" | "volume";
/** Segment easing to the next key; the UI names them Linear, Ease in, Ease out, Smooth and Hold. */
export type Ease = "hold" | "linear" | "in" | "out" | "in_out" | { bezier: [number, number, number, number] };
export interface Key {
  /** Media time (clips: source time). */
  t: Ticks;
  v: number;
  ease: Ease;
}
export type Param = { fixed: number } | { keys: Key[] };
export type Anim = Partial<Record<Prop, Param>>;
export type TransitionKind = "dissolve" | "dip_black" | "dip_white" | "wipe_left" | "wipe_right";
export interface Transition {
  kind: TransitionKind;
  /** Whole frames, centred on the cut. */
  duration: Ticks;
  ease?: Ease;
}
/** Mixer strip: gain -96..+24 dB, pan -1 (left)..1 (right). */
export interface Strip {
  gain_db: number;
  pan: number;
  mute: boolean;
  solo: boolean;
}

/** An item on a free track. Media time at offset d into it = key_base + floor(d * num / den). */
export interface Item {
  id: string;
  kind: "clip" | "title" | "audio";
  start: Ticks;
  duration: Ticks;
  /** The main clip it is connected to (it moves with that clip), or null. */
  anchor: string | null;
  media_id: string | null;
  source_in: Ticks;
  source_out: Ticks;
  speed: Speed;
  key_base: Ticks;
  anim: Anim;
  text: string | null;
  /** Video clips only (null for titles and sounds; absent in old snapshots). */
  framing?: Framing | null;
}

export interface Track {
  id: string;
  kind: "video" | "audio";
  name: string;
  mix: Strip;
  /** Saved with the project; the editor keeps hands off a locked track (absent in old snapshots). */
  locked?: boolean;
  items: Item[];
}

/** One meter reading in LUFS / dBTP (-120 = silence). */
export interface Level {
  momentary: number;
  short_term: number;
  true_peak: number;
}
export interface Meters {
  master: Level;
  /** track null = the main track. */
  strips: { track: string | null; level: Level }[];
}

/** Main track clip. The main track is magnetic: its position is the sum of the clips before it. */
export interface Clip {
  id: string;
  media_id: string;
  source_in: Ticks;
  source_out: Ticks;
  grade: Grade;
  /** Timeline length (speed applied). */
  duration: Ticks;
  speed: Speed;
  anim: Anim;
  /** Transition into the next clip. */
  out: Transition | null;
  framing: Framing;
}

export type TitleFont = "Space Grotesk" | "Inter" | "JetBrains Mono";
export interface TitleStyle {
  font: TitleFont;
  size: number;
  color: string;
  position: "top" | "center" | "lower-third";
}

export interface TitleClip {
  id: string;
  start: Ticks;
  duration: Ticks;
  text: string;
  style: TitleStyle;
}

export interface MusicClip {
  id: string;
  media_id: string;
  start: Ticks;
  source_in: Ticks;
  source_out: Ticks;
  gain_db: number;
  fade_in: Ticks;
  fade_out: Ticks;
}

export interface Timeline {
  main: Clip[];
  titles: TitleClip[];
  music: MusicClip[];
  /** Free tracks: video tracks draw above main in this order (last = top), then audio tracks. `titles` and `music` are views of their items. */
  tracks: Track[];
  main_mix: Strip;
  master_gain_db: number;
  /** Project look, used by clips with no look and a neutral fix. */
  project_grade: Grade | null;
}

export interface Project {
  id: string;
  name: string;
  path: string | null;
  canvas: Canvas;
  export_preset: PresetId;
  keymap: KeymapId;
  media: MediaRef[];
  timeline: Timeline;
  /** Names of LUTs the project uses that aren't in the LUT store (those grades render without them). */
  missing_luts?: string[];
}

export interface Snapshot {
  /** The project file on disk has every edit (an autosave only guards against a crash). */
  saved: boolean;
  project: Project;
  undo_label: string | null;
  redo_label: string | null;
}

export interface RecentProject {
  name: string;
  path: string;
  modified: string;
}

/** The project reopened from its journal after a crash (D26); `at` is ISO 8601 UTC. */
export interface Recovered {
  snapshot: Snapshot;
  at: string;
}

export interface Encoder {
  label: string;
  hardware: boolean;
}

/** Error shape the core returns from any command; `code` picks the friendly message and fix button. */
export interface ApiError {
  code: string;
  message: string;
}

// Events the core emits.
/** What an import gives back: the project, and a sentence per file that couldn't be opened. */
export interface Imported extends Snapshot {
  failed: string[];
}
export interface ImportProgress {
  done: number;
  total: number;
  name: string;
}
export interface ProxyProgress {
  media_id: string;
  proxy: ProxyState;
}
export interface ExportProgress {
  job: string;
  progress: number;
}
export interface ExportDone {
  job: string;
  path: string;
}
export interface ExportFailed {
  job: string;
  error: ApiError;
}
export interface CloseAsk {
  /** Edits that aren't in the project file. */
  unsaved: boolean;
  /** A running export would stop. */
  exporting: boolean;
}

export interface EventMap {
  "import-progress": ImportProgress;
  "proxy-progress": ProxyProgress;
  "export-progress": ExportProgress;
  "export-done": ExportDone;
  "export-failed": ExportFailed;
  playhead: { ticks: Ticks; playing: boolean };
  autosaved: { at: string };
  /** The window's X was pressed with something to lose; answer with `close_answer`. */
  "close-requested": CloseAsk;
  /** Tauri's own event for files dropped from Explorer (physical-pixel position). */
  "tauri://drag-drop": { paths: string[]; position: { x: number; y: number } };
}

/** Every edit, by name, with its arguments. The core's command registry uses the same names. */
export interface CommandMap {
  "history.undo": Record<string, never>;
  "history.redo": Record<string, never>;
  "project.rename": { name: string };
  "project.set_canvas": { aspect: AspectId };
  "timeline.append": { media_id: string };
  "timeline.insert": { media_id: string; index: number };
  "clip.split": { at: Ticks; clip_id?: string };
  "clip.trim": { clip_id: string; edge: "in" | "out"; delta: Ticks };
  "clip.ripple_trim": { at: Ticks; edge: "start" | "end" };
  "clip.delete": { clip_id: string };
  "clip.move": { clip_id: string; index: number };
  "title.add": { start: Ticks; duration: Ticks; text: string };
  "title.update": { id: string; start?: Ticks; text?: string; style?: Partial<TitleStyle> };
  "music.add": { media_id: string; start: Ticks };
  "music.update": { id: string; start?: Ticks; gain_db?: number; fade_in?: Ticks; fade_out?: Ticks; drag?: number };
  /** Set `parts` (default all) of `grade` on main-track clips. Same `drag` number = one undo step (strength drags). */
  "grade.set": { clip_ids: string[]; grade: Grade; parts?: GradeParts; drag?: number };
  "grade.set_project": { grade: Grade | null; drag?: number };
  /** Copy clip `from`'s grade to every main-track clip. */
  "grade.apply_to_all": { from: string };
  /** Mark video media as Apple Log (or not). */
  "media.set_apple_log": { media_id: string; on: boolean };
  /** Camera LUT for video or photo media, or null to clear (undoable). */
  "media.set_input_lut": { media_id: string; lut: LutRef | null };

  /** Free track at `index` in the track list (append when absent). */
  "track.add": { kind: "video" | "audio"; index?: number; name?: string };
  "track.remove": { track_id: string };
  "track.move": { track_id: string; index: number };
  "track.set_lock": { track_id: string; locked: boolean };
  /** Whole media on a free track at `start`; connected to the main clip under `start` unless `anchor` is false. */
  "item.add": { track_id: string; media_id: string; start: Ticks; anchor?: boolean };
  /** Move to `start` (connected items stay connected), optionally onto another track of the same kind. */
  "item.move": { item_id: string; start: Ticks; track_id?: string; drag?: number };
  "item.trim": { item_id: string; edge: "start" | "end"; to: Ticks; drag?: number };
  "item.remove": { item_id: string };
  /** Connect to `clip_id` (default: the main clip under the item). */
  "item.anchor": { item_id: string; clip_id?: string };
  "item.unanchor": { item_id: string };
  /** Un-keyed value of a main clip or item property. */
  "param.set": { target: string; prop: Prop; v: number; drag?: number };
  "key.set": { target: string; prop: Prop; t: Ticks; v: number; ease?: Ease; drag?: number };
  "key.remove": { target: string; prop: Prop; t: Ticks };
  "key.ease": { target: string; prop: Prop; t: Ticks; ease: Ease };
  /** Transition on the cut after main clip `clip_id` (null removes it). */
  "transition.set": { clip_id: string; transition: Transition | null; drag?: number };
  "speed.set": { id: string; num: number; den: number; keep_pitch: boolean };
  /** Mixer strip of a free track, or of the main track when `track_id` is null. */
  "mix.set": { track_id: string | null; mix: Strip; drag?: number };
  "mix.master": { gain_db: number; drag?: number };
  /** Crop, straighten and pan/zoom of a main clip or a video item. */
  "framing.set": { clip_id: string; framing: Framing; drag?: number };
}
export type CommandName = keyof CommandMap;
