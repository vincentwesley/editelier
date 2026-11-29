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
export type PresetId = "youtube-1080" | "youtube-4k" | "tiktok" | "instagram-reel" | "instagram-45" | "master" | "youtube-av1" | "master-av1";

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
}
export type GradeParts = "all" | "fix" | "look" | "film";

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

/** Main track clip. The main track is magnetic: its position is the sum of the clips before it. */
export interface Clip {
  id: string;
  media_id: string;
  source_in: Ticks;
  source_out: Ticks;
  grade: Grade;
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
}

export interface Snapshot {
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
export interface EventMap {
  "import-progress": ImportProgress;
  "proxy-progress": ProxyProgress;
  "export-progress": ExportProgress;
  "export-done": ExportDone;
  "export-failed": ExportFailed;
  playhead: { ticks: Ticks; playing: boolean };
  autosaved: { at: string };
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
  "music.update": { id: string; start?: Ticks; gain_db?: number; fade_in?: Ticks; fade_out?: Ticks };
  /** Set `parts` (default all) of `grade` on main-track clips. Same `drag` number = one undo step (strength drags). */
  "grade.set": { clip_ids: string[]; grade: Grade; parts?: GradeParts; drag?: number };
  "grade.set_project": { grade: Grade | null; drag?: number };
  /** Copy clip `from`'s grade to every main-track clip. */
  "grade.apply_to_all": { from: string };
  /** Mark video media as Apple Log (or not). */
  "media.set_apple_log": { media_id: string; on: boolean };
}
export type CommandName = keyof CommandMap;
