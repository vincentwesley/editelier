// Typed bridge to the Rust core. Inside Tauri it calls the real commands; anywhere else (plain browser, Vitest,
// Playwright) it falls back to the in-memory mock so the UI runs on its own.
import { createMock } from "./mock";
import type {
  AspectId,
  BeforeAfter,
  CarouselMode,
  CommandMap,
  Fix,
  Imported,
  FramingSource,
  CommandName,
  Grade,
  LoadedLook,
  Encoder,
  EventMap,
  KeymapId,
  LookInfo,
  LutInfo,
  Meters,
  PresetId,
  RecentProject,
  Recovered,
  Snapshot,
  Ticks,
} from "./types";

export interface Backend {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen<K extends keyof EventMap>(event: K, cb: (payload: EventMap[K]) => void): Promise<() => void>;
}

interface TauriInternals {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  transformCallback: (cb: (e: { payload: unknown; id: number }) => void, once?: boolean) => number;
}

function tauriBackend(t: TauriInternals): Backend {
  return {
    invoke: <T>(cmd: string, args?: Record<string, unknown>) => t.invoke(cmd, args) as Promise<T>,
    // Same calls @tauri-apps/api/event makes, without the dependency.
    async listen(event, cb) {
      const handler = t.transformCallback((e) => cb(e.payload as never));
      const id = (await t.invoke("plugin:event|listen", { event, target: { kind: "Any" }, handler })) as number;
      return () => void t.invoke("plugin:event|unlisten", { event, eventId: id });
    },
  };
}

const internals = (globalThis as { __TAURI_INTERNALS__?: TauriInternals }).__TAURI_INTERNALS__;
export const inTauri = !!internals;
let backend: Backend = internals ? tauriBackend(internals) : createMock();

/** Tests swap in a fresh mock. */
export function useBackend(b: Backend): void {
  backend = b;
}

export const runCommand = <K extends CommandName>(name: K, args: CommandMap[K]) =>
  backend.invoke<Snapshot>("run_command", { name, args });
export const undo = () => runCommand("history.undo", {});
export const redo = () => runCommand("history.redo", {});

// Tauri command arguments are camelCase on the wire (`export_preset` -> `exportPreset`).
export const projectNew = ({ export_preset, ...a }: { name: string; aspect: AspectId; export_preset: PresetId; keymap: KeymapId }) =>
  backend.invoke<Snapshot>("project_new", { ...a, exportPreset: export_preset });
export const projectOpen = (path: string) => backend.invoke<Snapshot>("project_open", { path });
export const projectSave = (path?: string) => backend.invoke<Snapshot>("project_save", { path: path ?? null });
/** Answers `close-requested`; `save` and `discard` close the window (saving failed: it stays and this rejects). */
export const closeAnswer = (answer: "save" | "discard" | "cancel") => backend.invoke<null>("close_answer", { answer });
export const recentProjects = () => backend.invoke<RecentProject[]>("recent_projects");
/** Once at launch: the project recovered after a crash, or null. */
export const projectRecover = () => backend.invoke<Recovered | null>("project_recover");

export const importMedia = (paths: string[]) => backend.invoke<Imported>("import_media", { paths });

// The native viewer (preview.ts): its physical-pixel rect, and a key press for measure mode.
export const previewSetRect = (rect: { x: number; y: number; w: number; h: number; dpr: number }) =>
  backend.invoke<void>("preview_set_rect", { rect });
export const uiKey = (key: string) => backend.invoke<void>("ui_key", { key });

// Native pickers (file dialogs live in the shell); each resolves null when the user cancels.
export const pickMedia = () => backend.invoke<string[] | null>("dialog_open_media");
export const pickProject = () => backend.invoke<string | null>("dialog_open_project");
export const pickFolder = () => backend.invoke<string | null>("dialog_pick_folder");
export const pickLut = () => backend.invoke<string | null>("dialog_open_lut");

// LUT store (D28): imported .cube files, referenced by hash. Creative LUTs go through grade.set (parts "lut"),
// camera LUTs through runCommand("media.set_input_lut").
export const lutImport = (path: string) => backend.invoke<LutInfo>("lut_import", { path });
export const lutList = () => backend.invoke<LutInfo[]>("lut_list");
/** Resolves the open project's snapshot (null when none is open). */
export const lutRemove = (hash: string) => backend.invoke<Snapshot | null>("lut_remove", { hash });

// Look files (.editelier-look): the shell shows the native dialogs; resolve false / null when cancelled.
export const lookExport = (grade: Grade, name: string) => backend.invoke<boolean>("look_export", { grade, name });
export const lookImport = () => backend.invoke<LoadedLook | null>("look_import");

export const exportEncoder = () => backend.invoke<Encoder>("export_encoder");
export const exportStart = (preset: PresetId, path: string, range: { start: Ticks; end: Ticks } | null = null) =>
  backend.invoke<string>("export_start", { preset, path, range });
export const exportCancel = (job: string) => backend.invoke<void>("export_cancel", { job });
/** "Save photo" (D27): the frame at `at` (default: the playhead) at canvas size, or `clip`'s own picture at its crop size. `.jpg`/`.png`; never overwrites; resolves the path written. */
export const exportStill = (path: string, opts: { at?: Ticks | null; clip?: string | null; quality?: number | null } = {}) =>
  backend.invoke<string>("export_still", { path, at: opts.at ?? null, clip: opts.clip ?? null, quality: opts.quality ?? null });
/** Carousel (D27): numbered 1080x1350 slides next to `path` (`<name>-01.jpg`, ...); resolves the paths written. */
export const exportCarousel = (path: string, mode: CarouselMode, opts: { slides?: number | null; clip?: string | null; quality?: number | null } = {}) =>
  backend.invoke<string[]>("export_carousel", { path, mode, slides: opts.slides ?? null, clip: opts.clip ?? null, quality: opts.quality ?? null });
/** The crop editor's unframed picture of `clip`. */
export const framingSource = (clip: string, at: Ticks | null = null) => backend.invoke<FramingSource>("framing_source", { clip, at });
export const revealPath = (path: string) => backend.invoke<void>("reveal_path", { path });

// Looks (D24). Grade edits go through runCommand("grade.set" | "grade.set_project" | "grade.apply_to_all").
export const looksList = () => backend.invoke<LookInfo[]>("looks_list");
/** 13 PNG data URLs (192x108) of `clip`'s frame at `at` (default: the playhead): each look in strip order, then no look. */
export const gradeThumbnails = (clip: string, at: Ticks | null = null) => backend.invoke<string[]>("grade_thumbnails", { clip, at });
/** Auto Fix (exposure + white balance) of `clip`'s frame at `at`; store it with grade.set parts "fix". */
export const gradeAutoFix = (clip: string, at: Ticks | null = null) => backend.invoke<Fix>("grade_auto_fix", { clip, at });
/** Preview-only skin-protect overlay ("Show protected area"). */
export const previewShowSkinMask = (on: boolean) => backend.invoke<void>("preview_show_skin_mask", { on });
export type ScopeName = "off" | "waveform" | "parade" | "histogram" | "vectorscope";
/** Viewer scope overlay (preview only), drawn on the GPU in the preview's corner. */
export const previewScope = (kind: ScopeName) => backend.invoke<void>("preview_scope", { kind });
export const previewBeforeAfter = (b: BeforeAfter) => backend.invoke<void>("preview_before_after", { mode: b.mode, x: b.mode === "split" ? (b.x ?? null) : null });

/** Live mixer meters (master + strips), ~15 updates a second while playing. */
export const mixerMeters = () => backend.invoke<Meters>("mixer_meters");

export const transportPlay =(rate: number) => backend.invoke<void>("transport_play", { rate });
export const transportSeek = (ticks: Ticks) => backend.invoke<void>("transport_seek", { ticks });

export const listen = <K extends keyof EventMap>(event: K, cb: (p: EventMap[K]) => void) => backend.listen(event, cb);
