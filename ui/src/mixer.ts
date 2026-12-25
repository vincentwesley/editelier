// Mixer tab: one strip per track (main first, then free tracks) plus master, each with a fader, pan, mute/solo
// and a live meter from the core (`mixer_meters`). Strips rebuild on edits; meters update in place.
import * as api from "./api/commands";
import type { Level, Project, Strip } from "./api/types";
import { $, h } from "./dom";
import { onSettled, range, sliding } from "./slide";
import { edit, state, subscribe } from "./state";

const FADER = { min: -60, max: 12 }; // dB shown on the fader; the core takes -96..+24
const METER = { min: -60, max: 0 };
const db = (v: number) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`;
const panText = (v: number) => (Math.abs(v) < 0.005 ? "Centre" : `${v < 0 ? "L" : "R"} ${Math.round(Math.abs(v) * 100)}`);
const key = (track: string | null) => track ?? "main";

function slider(id: string, label: string, min: number, max: number, step: number, value: number, fmt: (v: number) => string, commit: (v: number, drag: number) => unknown): HTMLElement {
  return h(
    "div",
    { class: "field" },
    h("span", {}, h("label", { for: id }, label), h("output", { id: `${id}-out`, for: id, class: "mono" }, fmt(value))),
    range({ id, min, max, step, value: Math.min(max, Math.max(min, value)), show: fmt, commit }),
  );
}

const meter = (k: string, name: string) => h("meter", { id: `meter-${k}`, class: "mixer__meter", min: METER.min, max: METER.max, low: -18, high: -6, optimum: -23, value: METER.min, "aria-label": `${name} level` });

function strip(name: string, track: string | null, mix: Strip): HTMLElement {
  const k = key(track);
  const set = (patch: Partial<Strip>, drag?: number) => edit("mix.set", { track_id: track, mix: { ...mix, ...patch }, ...(drag ? { drag } : {}) });
  const toggle = (label: string, text: string, on: boolean, patch: Partial<Strip>) => h("button", { type: "button", class: "tbtn", id: `mix-${k}-${text}`, "aria-label": `${label} ${name}`, "aria-pressed": String(on), onclick: () => void set(patch) }, text);
  return h(
    "section",
    { class: "mixer__strip", "aria-label": `${name} strip` },
    h("h4", { title: name }, name),
    meter(k, name),
    slider(`mix-${k}-gain`, "Volume", FADER.min, FADER.max, 0.5, mix.gain_db, db, (v, drag) => set({ gain_db: v }, drag)),
    slider(`mix-${k}-pan`, "Pan", -1, 1, 0.05, mix.pan, panText, (v, drag) => set({ pan: v }, drag)),
    h("div", { class: "row" }, toggle("Mute", "M", mix.mute, { mute: !mix.mute }), toggle("Solo", "S", mix.solo, { solo: !mix.solo })),
  );
}

function render(p: Project): void {
  if (sliding()) return; // runs again when the slider is let go
  const box = $("#mixer");
  const focused = box.contains(document.activeElement) ? document.activeElement!.id : "";
  const tl = p.timeline;
  box.replaceChildren(
    h("p", { class: "muted" }, "Volume and pan per track. Solo plays only the soloed tracks."),
    h(
      "div",
      { class: "mixer__strips" },
      strip("Main", null, tl.main_mix),
      ...tl.tracks.map((t) => strip(t.name, t.id, t.mix)),
      h(
        "section",
        { class: "mixer__strip mixer__strip--master", "aria-label": "Master strip" },
        h("h4", {}, "Master"),
        meter("master", "Master"),
        slider("mix-master-gain", "Volume", FADER.min, FADER.max, 0.5, tl.master_gain_db, db, (v, drag) => edit("mix.master", { gain_db: v, drag })),
      ),
    ),
  );
  if (focused) document.getElementById(focused)?.focus();
}

function showLevels(master: Level, strips: { track: string | null; level: Level }[]): void {
  const set = (k: string, l: Level) => {
    const m = document.getElementById(`meter-${k}`) as HTMLMeterElement | null;
    if (!m) return;
    m.value = Math.max(METER.min, Math.min(METER.max, l.momentary));
    m.title = l.momentary <= -120 ? "Silent" : `${l.momentary.toFixed(1)} LUFS, peak ${l.true_peak.toFixed(1)} dBTP`;
  };
  set("master", master);
  for (const s of strips) set(key(s.track), s.level);
}

let busy = false;
async function poll(): Promise<void> {
  if (busy || $("#mixer").hidden || !state.snap) return;
  busy = true;
  try {
    const m = await api.mixerMeters();
    showLevels(m.master, m.strips);
  } catch {
    /* meters are best effort: the next tick tries again */
  } finally {
    busy = false;
  }
}

export function initMixer(): void {
  let last: Project | null = null;
  let wasPlaying = false;
  onSettled(() => state.snap && render(state.snap.project));
  subscribe((s) => {
    const p = s.snap?.project ?? null;
    if (p && p !== last) render(p);
    last = p;
    // One last read when playback stops, so the meters fall back to silence.
    if (wasPlaying && !s.rate) void poll();
    wasPlaying = !!s.rate;
  });
  // ~15 readings a second while playing and the tab is open.
  setInterval(() => state.rate && void poll(), 66);
}
