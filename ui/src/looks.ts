// The Looks panel (D24, R06 §6.3): a strip of live look thumbnails, strength, skin protect, Light & colour,
// scope, copy/paste grade and before/after. Built once; render() only syncs values so drags never lose focus.
import * as api from "./api/commands";
import { NEUTRAL_GRADE, type BeforeAfter, type Clip, type Grade, type GradeParts, type LookInfo, type LutRef, type Project } from "./api/types";

import { advanced } from "./advanced";
import { $, announce, h } from "./dom";
import { detent, editedGrade, fmt, followsProject, gradeEdit, gridMove, isNeutralFix, partsOf, scopeIds, skinOn, targetClip, type Scope } from "./grade";
import { chordOf } from "./keymap";
import { clipLength, mainStarts } from "./model";
import { importLut, initLuts, luts, lutSelect, onLutsChange, refreshLuts } from "./luts";
import { edit, state, subscribe } from "./state";
import { showError, toast } from "./toast";

const project = () => state.snap?.project ?? null;

let looks: LookInfo[] = [];
let scope: Scope = "clip";
let clipboard: Grade | null = null;
let pasteParts: GradeParts = "all";
let split = false;
let splitX = 0.5;
let before = false;
let heldCode: string | null = null;
let skinView = false;
let scopeOn = false;
let projectId: string | null = null;

// ---- sending edits: latest wins while one is in flight; one `drag` id per slider gesture = one undo step ----
let busy = false;
let queued: (() => Promise<unknown>) | null = null;
function send(fn: () => Promise<unknown>): void {
  if (busy) return void (queued = fn);
  busy = true;
  void fn().finally(() => {
    busy = false;
    const q = queued;
    queued = null;
    if (q) send(q);
  });
}
let dragSeq = Date.now();
let drag: { input: HTMLInputElement; id: number } | null = null;

function target(p: Project): Clip | null {
  return targetClip(p, state.selection, state.playhead);
}

function apply(patch: Partial<Grade>, dragId?: number, parts = partsOf(patch), from?: Grade): void {
  const p = project();
  if (!p) return;
  const t = target(p);
  const base = editedGrade(p, scope, t);
  const e = gradeEdit(scope, scopeIds(p, scope, t, state.picked), base, from ?? { ...base, ...patch }, parts, dragId);
  if (!e) return void toast("Add a clip to the timeline to grade it.");
  send(() => edit(e.name, e.args as never));
}

// ---- before / after ----
function pushCompare(): void {
  const b: BeforeAfter = before ? { mode: "full" } : split ? { mode: "split", x: splitX } : { mode: "off" };
  $("#compare").hidden = !before && !split;
  $("#compare-flag").hidden = !before;
  $("#compare-split").hidden = before || !split;
  $("#looks-split").setAttribute("aria-pressed", String(split));
  document.dispatchEvent(new Event("editelier:layout"));
  api.previewBeforeAfter(b).catch((e) => showError(e));
}

/** The All actions menu can't hold a key: there it toggles. */
export function toggleBefore(): void {
  before = !before;
  pushCompare();
  announce(before ? "Showing the original" : "Showing the grade");
}

function release(): void {
  if (!heldCode) return;
  heldCode = null;
  before = false;
  pushCompare();
}

/** "Show protected area": the preview's skin-mask overlay. */
function setSkinView(on: boolean): void {
  skinView = on;
  $("#looks-skin-view")?.setAttribute("aria-pressed", String(on));
  api.previewShowSkinMask(on).catch((e) => showError(e));
}

/** Scopes overlay in the viewer's corner (D28): off by default, one kind at a time. */
type ScopeKind = Exclude<api.ScopeName, "off">;
const SCOPES: [ScopeKind, string, string][] = [
  ["waveform", "Waveform", "Brightness across the picture, left to right"],
  ["parade", "Parade", "Red, green and blue levels side by side"],
  ["histogram", "Histogram", "How many pixels sit at each brightness"],
  ["vectorscope", "Vectorscope", "Colour and saturation; the line marks skin tones"],
];
function pushScope(): void {
  const pick = $<HTMLSelectElement>("#looks-scope-kind");
  $("#looks-scopes").setAttribute("aria-pressed", String(scopeOn));
  pick.hidden = !scopeOn;
  pick.title = SCOPES.find(([v]) => v === pick.value)?.[2] ?? "";
  api.previewScope(scopeOn ? (pick.value as ScopeKind) : "off").catch((e) => showError(e));
}

/** Another project opened: the viewer starts plain (no before, split or mask). */
function resetViewer(): void {
  const was = before || split;
  before = split = false;
  heldCode = null;
  splitX = 0.5;
  $<HTMLInputElement>("#split-x").value = "500";
  if (was) pushCompare();
  if (skinView) setSkinView(false);
}

// ---- auto fix (R06 §4.2): computed by the core from the clip's frame, stored as the clip's fix ----
/** The playhead when it's inside clip `c`, else null (the core uses the clip's nearest frame). */
function frameAt(p: Project, c: Clip): number | null {
  const start = mainStarts(p.timeline.main)[p.timeline.main.indexOf(c)] ?? 0;
  return state.playhead >= start && state.playhead < start + clipLength(c) ? state.playhead : null;
}

/** Auto Fix each clip in scope (one undo step per clip); with `look`, also applies that look in the same step. */
function autoFix(ids: string[], look?: { look: string; strength: number }): void {
  const p = project();
  if (!p || !ids.length) return void toast("Add a clip to the timeline to grade it.");
  send(async () => {
    for (const id of ids) {
      const c = p.timeline.main.find((x) => x.id === id);
      if (!c) continue;
      let fix = c.grade.fix;
      if (!look || isNeutralFix(fix)) {
        try {
          fix = await api.gradeAutoFix(id, frameAt(p, c));
        } catch (e) {
          if (!look) return void showError(e);
        }
      }
      const parts = look ? "all" : "fix";
      if (!(await edit("grade.set", { clip_ids: [id], grade: { ...c.grade, ...look, fix }, parts }))) return;
    }
  });
}

/** Natural = auto fix + its gentle contrast: clips with a neutral fix get one, once, so it stays editable. */
function applyNatural(strength: number): void {
  const p = project();
  if (!p) return;
  const ids = scope === "project" ? [] : scopeIds(p, scope, target(p), state.picked);
  const fresh = ids.some((id) => isNeutralFix(p.timeline.main.find((c) => c.id === id)!.grade.fix));
  if (!fresh) return apply({ look: "natural", strength });
  autoFix(ids, { look: "natural", strength });
}

// ---- copy / paste ----
export function copyGrade(): void {
  const p = project();
  if (!p) return;
  const t = target(p);
  if (scope !== "project" && !t) return void toast("Select a clip to copy its grade.");
  clipboard = editedGrade(p, scope, t);
  $<HTMLButtonElement>("#looks-paste").disabled = false;
  toast("Grade copied", { kind: "ok", ms: 2500 });
}

export function pasteGrade(): void {
  if (!clipboard) return void toast("Copy a grade first (Ctrl+Alt+C).");
  apply({}, undefined, pasteParts, clipboard);
}

// ---- thumbnails: refresh when the graded frame settles ----
let thumbKey = "";
let thumbTimer: ReturnType<typeof setTimeout> | undefined;
let thumbReq = 0;

function refreshThumbs(p: Project, t: Clip | null): void {
  const grid = $("#looks-grid");
  if (!t || state.rate) return;
  const i = p.timeline.main.indexOf(t);
  const start = mainStarts(p.timeline.main)[i] ?? 0;
  const inside = state.playhead >= start && state.playhead < start + clipLength(t);
  const key = [t.id, inside ? state.playhead : "edge", JSON.stringify(t.grade.fix), JSON.stringify(p.timeline.project_grade)].join("|");
  if (key === thumbKey) return;
  thumbKey = key;
  grid.classList.add("is-loading");
  grid.setAttribute("aria-busy", "true");
  clearTimeout(thumbTimer);
  thumbTimer = setTimeout(async () => {
    const n = ++thumbReq;
    try {
      const urls = await api.gradeThumbnails(t.id, inside ? state.playhead : null);
      if (n !== thumbReq) return;
      // Tiles are None then the looks; the core sends the looks, then None.
      grid.querySelectorAll<HTMLImageElement>(".look img").forEach((img, k) => (img.src = urls[k === 0 ? looks.length : k - 1] ?? ""));
      $("#looks-note").hidden = true;
    } catch (e) {
      if (n !== thumbReq) return;
      const thumb = p.media.find((m) => m.id === t.media_id)?.thumbnail;
      if (thumb) grid.querySelector<HTMLImageElement>(".look img")!.src = thumb;
      const note = $("#looks-note");
      note.textContent = (e as { message?: string }).message ?? "Previews aren't available right now.";
      note.hidden = false;
    }
    grid.classList.remove("is-loading");
    grid.removeAttribute("aria-busy");
  }, 250);
}

// ---- building blocks ----
function slider(o: { id: string; label: string; min: number; max: number; step: number; show: (v: number) => string; patch: (v: number) => Partial<Grade>; snap?: (v: number) => number; list?: string }) {
  const out = h("output", { id: `${o.id}-out`, for: o.id, class: "mono" });
  const input = h("input", { id: o.id, type: "range", class: "range", min: o.min, max: o.max, step: o.step, list: o.list ?? null, title: "Double-click to reset" });
  const value = () => (o.snap ?? Number)(Number(input.value));
  input.addEventListener("input", () => {
    const v = value();
    out.textContent = o.show(v);
    if (drag?.input !== input) drag = { input, id: ++dragSeq };
    apply(o.patch(v), drag.id);
  });
  input.addEventListener("change", () => {
    input.value = String(value()); // lands on the detent
    if (drag?.input === input) drag = null;
  });
  input.addEventListener("dblclick", () => {
    const reset = o.snap ? 100 : 0;
    input.value = String(reset);
    out.textContent = o.show(reset);
    drag = null;
    apply(o.patch(reset));
  });
  const el = h("div", { class: "field looks__slider" }, h("span", {}, h("label", { for: o.id }, o.label), out), input);
  return { el, input, out, show: o.show };
}

const strength = slider({ id: "looks-strength", label: "Strength", min: 0, max: 150, step: 1, list: "looks-ticks", show: fmt.strength, snap: detent, patch: (v) => ({ strength: v / 100 }) });
strength.el.classList.add("looks__strength");
const fixSliders = [
  { s: slider({ id: "looks-exposure", label: "Light", min: -3, max: 3, step: 0.05, show: fmt.exposure, patch: (v) => ({ fix: { ...cur().fix, exposure: v } }) }), get: (g: Grade) => g.fix.exposure, k: 1 },
  { s: slider({ id: "looks-temp", label: "Warmth", min: -100, max: 100, step: 1, show: (v) => fmt.amount(v / 100), patch: (v) => ({ fix: { ...cur().fix, temp: v / 100 } }) }), get: (g: Grade) => g.fix.temp, k: 100 },
  { s: slider({ id: "looks-tint", label: "Tint", min: -100, max: 100, step: 1, show: (v) => fmt.amount(v / 100), patch: (v) => ({ fix: { ...cur().fix, tint: v / 100 } }) }), get: (g: Grade) => g.fix.tint, k: 100 },
];
// Creative LUT (D28): after the look, strength mixed in log.
const lutStrength = slider({
  id: "looks-lut-strength",
  label: "LUT strength",
  min: 0,
  max: 150,
  step: 1,
  show: fmt.strength,
  snap: detent,
  patch: (v) => {
    const l = cur().lut;
    return { lut: l ? { ...l, strength: v / 100 } : null };
  },
});
let lutKey = "";
const pickLut = (file: LutRef | null) => apply({ lut: file ? { file, strength: cur().lut?.strength ?? 1 } : null });
async function importCreative(): Promise<void> {
  const r = await importLut();
  if (r) pickLut(r);
}

// ---- look files (.editelier-look): save the edited grade, load one onto the scope like Paste grade (one undo step) ----
async function saveLook(): Promise<void> {
  const g = cur();
  try {
    if (await api.lookExport(g, looks.find((l) => l.id === g.look)?.name ?? "My look")) toast("Look saved", { kind: "ok", ms: 2500 });
  } catch (e) {
    showError(e);
  }
}

async function loadLook(): Promise<void> {
  try {
    const r = await api.lookImport();
    if (!r) return;
    if (r.grade.lut) await refreshLuts();
    apply({}, undefined, "all", r.grade);
    toast(`Look loaded: ${r.name}`, { kind: "ok", ms: 2500 });
  } catch (e) {
    showError(e);
  }
}

const lookFiles = h(
  "div",
  { class: "looks__paste" },
  h("button", { type: "button", id: "looks-save-file", class: "tbtn", title: "Save this grade as a look file to share or reuse", onclick: () => void saveLook() }, "Save look…"),
  h("button", { type: "button", id: "looks-load-file", class: "tbtn", title: "Apply a saved look file", onclick: () => void loadLook() }, "Load look…"),
);

const adv = advanced({ apply: (patch, dragId) => apply(patch, dragId), cur: () => cur(), nextDrag: () => ++dragSeq, foot: lookFiles });

function cur(): Grade {
  const p = project();
  return p ? editedGrade(p, scope, target(p)) : structuredClone(NEUTRAL_GRADE);
}

function tile(look: LookInfo | null, n: number): HTMLButtonElement {
  const id = look?.id ?? "";
  return h(
    "button",
    {
      type: "button",
      class: "look",
      "data-look": id,
      "aria-pressed": "false",
      tabindex: -1,
      title: look ? look.blurb : "No look: the clip as shot, plus Light & colour",
      onclick: () => {
        const g = cur();
        if (look?.id === "natural") return applyNatural(g.strength || 1);
        apply({ look: look?.id ?? null, strength: g.strength || 1 });
      },
      onfocus: () => blurb(look),
      onmouseenter: () => blurb(look),
    },
    h("span", { class: "look__frame", "data-n": String(n).padStart(2, "0") }, h("img", { alt: "", width: 192, height: 108, draggable: "false" })),
    h("span", { class: "look__name" }, look?.name ?? "None"),
  );
}

function blurb(look: LookInfo | null): void {
  $("#looks-blurb").textContent = look ? `${look.name}: ${look.blurb}` : "None: the clip as shot.";
}

function build(): HTMLElement[] {
  const grid = h("div", { id: "looks-grid", class: "looks__grid", role: "group", "aria-label": "Looks (arrow keys to move, Enter to apply)" }, tile(null, 0), ...looks.map((l, i) => tile(l, i + 1)));
  grid.addEventListener("keydown", (e) => {
    const tiles = [...grid.querySelectorAll<HTMLButtonElement>(".look")];
    const i = tiles.indexOf(document.activeElement as HTMLButtonElement);
    const cols = getComputedStyle(grid).gridTemplateColumns.split(" ").length;
    const j = gridMove(e.key, i, tiles.length, cols);
    if (j === null || i < 0) return;
    e.preventDefault();
    roving(tiles, j).focus();
  });
  grid.addEventListener("mouseleave", () => render(true));

  const scopeOpt = (v: Scope, label: string) =>
    h("label", { class: "seg__opt" }, h("input", { type: "radio", name: "looks-scope", value: v, checked: v === scope, onchange: () => ((scope = v), render(true)) }), h("span", {}, label));
  const parts: [GradeParts, string][] = [["all", "All"], ["look", "Look"], ["fix", "Light & colour"], ["film", "Film"], ["wheels", "Wheels"], ["curves", "Curves"], ["lut", "LUT"]];

  return [
    h("p", { class: "looks__target" }, h("span", { class: "looks__eyebrow" }, "Grading"), h("span", { id: "looks-target" })),
    grid,
    h("p", { id: "looks-blurb", class: "looks__blurb muted", "aria-live": "polite" }),
    h("p", { id: "looks-note", class: "note", hidden: true }),
    h("p", { id: "looks-follow", class: "looks__follow muted", hidden: true }),
    strength.el,
    h("datalist", { id: "looks-ticks" }, h("option", { value: 100 })),
    h(
      "div",
      { class: "row" },
      h("button", { type: "button", id: "looks-skin", class: "chip", "aria-pressed": "true", title: "Keeps skin tones natural under strong looks", onclick: toggleSkin }, "Skin protect"),
      h("button", { type: "button", id: "looks-skin-view", class: "chip", "aria-pressed": "false", title: "Stripes over the skin the look leaves alone (preview only)", onclick: () => setSkinView(!skinView) }, "Show protected area"),
      h("button", { type: "button", id: "looks-split", class: "chip", "aria-pressed": "false", title: "Original on the left, graded on the right", onclick: () => ((split = !split), pushCompare()) }, "Split view"),
    ),
    h(
      "div",
      { class: "looks__scopes" },
      h("button", { type: "button", id: "looks-scopes", class: "chip", "aria-pressed": "false", title: "Show a scope in the corner of the preview", onclick: () => ((scopeOn = !scopeOn), pushScope()) }, "Scopes"),
      h("select", { id: "looks-scope-kind", class: "hs-select", "aria-label": "Scope type", hidden: true, onchange: pushScope }, ...SCOPES.map(([v, l]) => h("option", { value: v }, l))),
    ),
    h("p", { class: "looks__hint muted" }, "Hold ", h("kbd", { id: "looks-before-key" }, "\\"), " to see the original."),
    h(
      "fieldset",
      { class: "seg" },
      h("legend", {}, "Apply to"),
      scopeOpt("clip", "This clip"),
      scopeOpt("selected", "Selected"),
      scopeOpt("project", "Whole project"),
    ),
    h("button", { type: "button", id: "looks-all", class: "tbtn", title: "Give every clip this clip's grade", onclick: applyToAll }, "Apply to all clips"),
    h(
      "div",
      { class: "looks__paste" },
      h("button", { type: "button", class: "tbtn", "data-action": "copyGrade" }, "Copy grade"),
      h("button", { type: "button", id: "looks-paste", class: "tbtn", "data-action": "pasteGrade", disabled: true }, "Paste grade"),
      h("select", { id: "looks-parts", class: "hs-select", "aria-label": "Paste", title: "Which parts Paste grade copies", onchange: (e: Event) => (pasteParts = (e.target as HTMLSelectElement).value as GradeParts) }, ...parts.map(([v, l]) => h("option", { value: v }, l))),
    ),
    h(
      "details",
      { class: "looks__more" },
      h("summary", {}, "Light & colour"),
      h("button", { type: "button", id: "looks-auto", class: "tbtn", title: "Set light and white balance from this frame", onclick: () => { const p = project(); if (p) autoFix(scopeIds(p, scope, target(p), state.picked)); } }, "Auto"),
      ...fixSliders.map((f) => f.s.el),
    ),
    h(
      "details",
      { class: "looks__more" },
      h("summary", {}, "LUT"),
      h(
        "div",
        { class: "looks__paste" },
        h("span", { id: "looks-lut-slot", class: "looks__lut" }),
        h("button", { type: "button", id: "looks-lut-import", class: "tbtn", title: "Add a .cube LUT file to your LUTs", onclick: () => void importCreative() }, "Import"),
      ),
      lutStrength.el,
    ),
    adv.el,
  ];
}

function toggleSkin(): void {
  const g = cur();
  if (g.skin_protect > 0) return apply({ skin_protect: 0 });
  apply({ skin_protect: skinOn(looks.find((l) => l.id === g.look)?.skin_protect_min) });
}

function applyToAll(): void {
  const p = project();
  const t = p && target(p);
  if (t) void edit("grade.apply_to_all", { from: t.id });
}

function roving(tiles: HTMLButtonElement[], j: number): HTMLButtonElement {
  tiles.forEach((t, k) => (t.tabIndex = k === j ? 0 : -1));
  return tiles[j]!;
}

// ---- sync ----
let lastKey = "";
let lastP: Project | null = null;
function render(force = false): void {
  const p = project();
  const panel = $("#looks");
  if (!p || panel.hidden || !looks.length) return;
  const key = [state.selection, state.picked.join(), state.playhead, state.rate, scope].join("|");
  if (!force && key === lastKey && p === lastP) return;
  lastKey = key;
  lastP = p;
  const t = target(p);
  const ids = scopeIds(p, "selected", t, state.picked);
  const selOpt = panel.querySelector<HTMLInputElement>('input[value="selected"]')!;
  selOpt.disabled = ids.length < 2;
  selOpt.nextElementSibling!.textContent = ids.length > 1 ? `Selected (${ids.length})` : "Selected";
  if (scope === "selected" && ids.length < 2) scope = "clip";
  panel.querySelector<HTMLInputElement>(`input[value="${scope}"]`)!.checked = true;

  const g = editedGrade(p, scope, t);
  const off = scope !== "project" && !t;
  const name = (c: Clip) => p.media.find((m) => m.id === c.media_id)?.name ?? "Missing media";
  $("#looks-target").textContent = scope === "project" ? "Whole project" : t ? (scope === "selected" ? `${ids.length} clips` : name(t)) : "Add a clip to the timeline";
  const lookName = (id: string | null) => looks.find((l) => l.id === id)?.name ?? null;
  const follow = $("#looks-follow");
  follow.hidden = !(scope !== "project" && t && followsProject(p, t));
  if (!follow.hidden) follow.textContent = `Following the project look${lookName(p.timeline.project_grade!.look) ? `: ${lookName(p.timeline.project_grade!.look)}` : ""}.`;

  const tiles = [...panel.querySelectorAll<HTMLButtonElement>(".look")];
  let active = 0;
  tiles.forEach((b, k) => {
    const on = (b.dataset.look || null) === g.look;
    if (on) active = k;
    b.setAttribute("aria-pressed", String(on));
    b.disabled = off;
  });
  if (!tiles.some((b) => b.tabIndex === 0) || !panel.contains(document.activeElement)) roving(tiles, active);
  if (!t) tiles[0]!.querySelector("img")!.removeAttribute("src");
  if (!panel.querySelector(".look:hover, .look:focus")) blurb(looks.find((l) => l.id === g.look) ?? null);

  if (drag?.input !== strength.input) strength.input.value = String(Math.round(g.strength * 100));
  strength.out.textContent = fmt.strength(Number(strength.input.value));
  strength.input.disabled = off || !g.look;
  for (const f of fixSliders) {
    if (drag?.input !== f.s.input) f.s.input.value = String(Math.round(f.get(g) * f.k * 100) / 100);
    f.s.out.textContent = f.s.show(Number(f.s.input.value));
    f.s.input.disabled = off;
  }
  const skin = $<HTMLButtonElement>("#looks-skin");
  skin.setAttribute("aria-pressed", String(g.skin_protect > 0));
  skin.disabled = off;
  const view = $<HTMLButtonElement>("#looks-skin-view");
  view.disabled = off || g.skin_protect <= 0;
  if (view.disabled && skinView) setSkinView(false);
  $<HTMLButtonElement>("#looks-auto").disabled = off || scope === "project";
  const lk = [luts().map((l) => l.hash).join(), g.lut?.file.hash ?? "", off].join("|");
  if (lk !== lutKey) {
    lutKey = lk;
    $("#looks-lut-slot").replaceChildren(lutSelect({ id: "looks-lut", label: "LUT", current: g.lut?.file ?? null, disabled: off, onpick: pickLut }));
  }
  if (drag?.input !== lutStrength.input) lutStrength.input.value = String(Math.round((g.lut?.strength ?? 1) * 100));
  lutStrength.out.textContent = fmt.strength(Number(lutStrength.input.value));
  lutStrength.input.disabled = off || !g.lut;
  $<HTMLButtonElement>("#looks-lut-import").disabled = off;
  adv.sync(g, off);
  $<HTMLButtonElement>("#looks-all").disabled = scope === "project" || !t || p.timeline.main.length < 2;
  $<HTMLButtonElement>("#looks-paste").disabled = !clipboard || off;
  $<HTMLButtonElement>("#looks-save-file").disabled = $<HTMLButtonElement>("#looks-load-file").disabled = off;
  const key2 = [...state.keys].find(([, a]) => a === "holdBefore")?.[0];
  $("#looks-before-key").textContent = key2 ?? "\\";
  refreshThumbs(p, t);
}

// ---- tabs ----
function selectTab(tab: HTMLElement, focus = false): void {
  for (const t of document.querySelectorAll<HTMLElement>(".side-tabs [role=tab]")) {
    const on = t === tab;
    t.setAttribute("aria-selected", String(on));
    t.tabIndex = on ? 0 : -1;
    $(`#${t.getAttribute("aria-controls")}`).hidden = !on;
  }
  if (focus) tab.focus();
  $("#editor").classList.toggle("is-looks", tab.id === "tab-looks");
  document.dispatchEvent(new Event("editelier:layout"));
  render(true);
}

export function initLooks(): void {
  const tabs = [...document.querySelectorAll<HTMLElement>(".side-tabs [role=tab]")];
  for (const t of tabs) {
    t.addEventListener("click", () => selectTab(t));
    t.addEventListener("keydown", (e) => {
      const j = gridMove(e.key, tabs.indexOf(t), tabs.length, 99);
      if (j === null || e.key === "ArrowUp" || e.key === "ArrowDown") return;
      e.preventDefault();
      selectTab(tabs[j]!, true);
    });
  }

  initLuts();
  onLutsChange(() => render(true));
  void api.looksList().then((l) => {
    looks = l;
    $("#looks").replaceChildren(...build());
    render(true);
  }, showError);

  // Split divider: kept as wide as the preview, so its value is the preview x (0..1).
  const x = $<HTMLInputElement>("#split-x");
  new ResizeObserver(() => (x.style.width = `${$("#preview").getBoundingClientRect().width}px`)).observe($("#preview"));
  let raf = 0;
  x.addEventListener("input", () => {
    splitX = Number(x.value) / 1000;
    cancelAnimationFrame(raf);
    raf = requestAnimationFrame(() => api.previewBeforeAfter({ mode: "split", x: splitX }).catch((e) => showError(e)));
  });

  // Hold-to-compare. Capture phase, before the editor's key handler (which skips prevented events).
  window.addEventListener(
    "keydown",
    (e) => {
      if ($("#editor").hidden || document.querySelector(":modal")) return;
      if ((e.target as HTMLElement).closest("input:not([type=range]), textarea, select, [contenteditable]")) return;
      if (state.keys.get(chordOf(e)) !== "holdBefore") return;
      e.preventDefault();
      if (heldCode) return;
      heldCode = e.code;
      before = true;
      pushCompare();
    },
    true,
  );
  window.addEventListener("keyup", (e) => e.code === heldCode && release(), true);
  window.addEventListener("blur", release);

  subscribe(() => {
    const id = state.snap?.project.id ?? null;
    if (id !== projectId) {
      if (projectId !== null) resetViewer();
      projectId = id;
    }
    render();
  });
}
