// Export, Keyboard shortcuts and About dialogs (native <dialog>, opened with showModal()).
import { version } from "../package.json";
import * as api from "./api/commands";
import type { CarouselMode, Clip, CloseAsk, KeymapId, MediaRef, PresetId, Project, Speed } from "./api/types";
import { $, announce, h } from "./dom";
import { panoramaRegion, shownRect } from "./framing";
import { ACTIONS, displayChord, KEYMAPS, type Action } from "./keymap";
import { ASPECTS, PRESETS, SPEEDS, speedRatio } from "./model";
import { edit, setKeymap, state, update } from "./state";
import { formatTimecode } from "./timecode";
import { showError, toast } from "./toast";

const dlg = (id: string) => $<HTMLDialogElement>(`#${id}`);

// ---- export ----
let job: string | null = null;
let lastPath = "";
let folder = "Videos";

function exportMode(mode: "idle" | "running" | "done" | "failed", status = ""): void {
  $("#export-run").hidden = mode === "idle";
  $("#export-cancel").hidden = mode !== "running";
  $("#export-reveal").hidden = mode !== "done";
  const go = $<HTMLButtonElement>("#export-go");
  go.hidden = mode === "running";
  go.textContent = mode === "done" ? "Done" : mode === "failed" ? "Try again" : "Export";
  $("#export-status").textContent = status;
  $<HTMLFieldSetElement>(".presets").disabled = mode === "running";
}

// Drops characters Windows forbids in file names, and control characters.
const safeName = (s: string) => [...s].filter((ch) => ch >= " " && !'<>:"/\\|?*'.includes(ch)).join("").trim();

export async function openExport(): Promise<void> {
  const p = state.snap?.project;
  if (!p) return;
  const d = dlg("export-dialog");
  if (!job) {
    const grid = $("#presets");
    const pick = p.export_preset ?? ASPECTS[p.canvas.aspect].preset;
    grid.replaceChildren(
      ...(Object.entries(PRESETS) as [PresetId, (typeof PRESETS)[PresetId]][]).map(([id, pr]) =>
        h(
          "label",
          { class: "preset" },
          h("input", { type: "radio", name: "preset", value: id, checked: id === pick }),
          h("span", { class: "preset__name" }, pr.label),
          h("span", { class: "preset__sum" }, pr.summary),
          pr.aspect && pr.aspect !== p.canvas.aspect ? h("span", { class: "preset__warn" }, `Your canvas is ${p.canvas.aspect}; this adds bars or crops.`) : null,
        ),
      ),
    );
    // In/out marks narrow the export: say so, with a one-click way out (people forget marks they set).
    const marked = state.markIn !== null || state.markOut !== null;
    $("#export-range").hidden = !marked;
    if (marked) {
      const tc = (t: number) => formatTimecode(t, p.canvas.frame_rate);
      $("#export-range-text").textContent = `Only the marked part is exported: ${tc(state.markIn ?? 0)} to ${state.markOut === null ? "the end" : tc(state.markOut)}.`;
    }
    $<HTMLInputElement>("#export-name").value = `${safeName(p.name) || "Untitled"}.mp4`;
    $("#export-folder").textContent = folder;
    exportMode("idle");
  }
  d.showModal();
  try {
    const enc = await api.exportEncoder();
    $("#export-encoder").textContent = enc.label;
  } catch {
    $("#export-encoder").textContent = "Auto";
  }
}

async function startExport(): Promise<void> {
  const nameInput = $<HTMLInputElement>("#export-name");
  let name = safeName(nameInput.value);
  if (!name) {
    nameInput.setAttribute("aria-invalid", "true");
    exportMode("failed", "Give the file a name.");
    return nameInput.focus();
  }
  nameInput.removeAttribute("aria-invalid");
  if (!/\.mp4$/i.test(name)) name += ".mp4";
  const preset = (new FormData($<HTMLFormElement>("#export-form")).get("preset") as PresetId) ?? "master";
  const range = state.markIn !== null || state.markOut !== null ? { start: state.markIn ?? 0, end: state.markOut ?? Number.MAX_SAFE_INTEGER } : null;
  try {
    exportMode("running", "Starting…");
    $<HTMLProgressElement>("#export-progress").value = 0;
    job = await api.exportStart(preset, `${folder}\\${name}`, range);
  } catch (e) {
    job = null;
    const err = e as { message?: string };
    exportMode("failed", err.message ?? "The export could not start.");
  }
}

// ---- photos (D27) ----
let photoFormat: "jpg" | "png" = "jpg";
const JPEG_QUALITY = 92;
const quality = () => (photoFormat === "jpg" ? JPEG_QUALITY : null);
const baseName = (p: Project) => safeName(p.name) || "Photo";

/** Main-track clips showing a photo, in timeline order, with their media. */
export function stillsOf(p: Project): { clip: Clip; media: MediaRef }[] {
  return p.timeline.main.flatMap((clip) => {
    const media = p.media.find((m) => m.id === clip.media_id && m.kind === "image");
    return media ? [{ clip, media }] : [];
  });
}

/** The selected photo clip (main track or a video track), or null. */
function selectedStill(p: Project): string | null {
  const id = state.selection;
  const mid = p.timeline.main.find((c) => c.id === id)?.media_id ?? p.timeline.tracks.flatMap((t) => t.items).find((i) => i.id === id && i.kind === "clip")?.media_id;
  return p.media.some((m) => m.id === mid && m.kind === "image") ? id : null;
}

/** "Save photo": the selected photo at its crop size, else the frame at the playhead at the canvas size. */
export async function savePhoto(): Promise<void> {
  const p = state.snap?.project;
  if (!p) return;
  if (!p.timeline.main.length && !p.timeline.tracks.some((t) => t.items.length)) return void toast("Add a photo or clip to the timeline first.");
  try {
    const path = await api.exportStill(`${folder}\\${baseName(p)}.${photoFormat}`, { at: state.playhead, clip: selectedStill(p), quality: quality() });
    announce("Photo saved");
    toast(`Photo saved to ${path}`, { kind: "ok", action: { label: "Show in folder", run: () => void api.revealPath(path).catch(showError) } });
  } catch (e) {
    showError(e, () => void savePhoto());
  }
}

let carouselPaths: string[] = [];

function carouselMode(): CarouselMode {
  return new FormData($<HTMLFormElement>("#carousel-form")).get("carousel-mode") === "panorama" ? "panorama" : "stills";
}

/** The photo a panorama split uses: the selected photo, else the widest one on the timeline. */
function panoramaClip(p: Project): { clip: string; media: MediaRef; framing: Clip["framing"] } | null {
  const sel = selectedStill(p);
  const stills = stillsOf(p);
  const aspect = (m: MediaRef) => m.probe.width / Math.max(1, m.probe.height);
  const pick = stills.find((s) => s.clip.id === sel) ?? [...stills].sort((a, b) => aspect(b.media) - aspect(a.media))[0];
  return pick ? { clip: pick.clip.id, media: pick.media, framing: pick.clip.framing } : null;
}

const slideCount = () => Math.min(20, Math.max(2, Math.round(Number($<HTMLInputElement>("#carousel-count").value)) || 3));

/** Preview strip: one tile per slide, cut from the bin thumbnails the way the export cuts the photos. */
function renderStrip(): void {
  const p = state.snap?.project;
  if (!p) return;
  const strip = $("#carousel-strip");
  const pano = carouselMode() === "panorama";
  $("#carousel-count-field").hidden = !pano;
  const tile = (thumb: string | null, style: (el: HTMLElement) => void = () => {}) => {
    const el = h("span", { class: "slide" });
    if (thumb) el.style.backgroundImage = `url("${thumb}")`;
    style(el);
    return el;
  };
  const empty = (msg: string) => {
    strip.replaceChildren(h("span", { class: "slide slide--empty" }, msg));
    strip.setAttribute("aria-label", msg);
  };
  if (!pano) {
    const stills = stillsOf(p).slice(0, 20);
    if (!stills.length) return empty("Put some photos on the timeline first.");
    strip.replaceChildren(...stills.map((s) => tile(s.media.thumbnail)));
    strip.setAttribute("aria-label", `${stills.length} ${stills.length === 1 ? "slide" : "slides"}, one per photo`);
    return;
  }
  const pc = panoramaClip(p);
  if (!pc) return empty("Put a wide photo on the timeline first.");
  const n = slideCount();
  const size = { w: Math.max(1, pc.media.probe.width), h: Math.max(1, pc.media.probe.height) };
  // The framed window (crop and shape; straighten ignored in this small preview), then the 4n:5 region inside it.
  const [wx, wy, ww, wh] = shownRect(pc.framing, size);
  const [rx, ry, rw, rh] = panoramaRegion({ w: ww * size.w, h: wh * size.h }, n);
  const R = [wx + rx * ww, wy + ry * wh, rw * ww, rh * wh] as const;
  const bgW = (72 * n) / R[2];
  const bgH = 90 / R[3];
  strip.replaceChildren(
    ...Array.from({ length: n }, (_, i) =>
      tile(pc.media.thumbnail, (el) => {
        el.style.backgroundSize = `${bgW}px ${bgH}px`;
        el.style.backgroundPosition = `${-(R[0] + (i * R[2]) / n) * bgW}px ${-R[1] * bgH}px`;
      }),
    ),
  );
  strip.setAttribute("aria-label", `${pc.media.name} split into ${n} slides`);
}

export function openCarousel(): void {
  const p = state.snap?.project;
  if (!p) return;
  const ex = dlg("export-dialog");
  if (ex.open) ex.close();
  const pc = panoramaClip(p);
  const ratio = pc ? pc.media.probe.width / Math.max(1, pc.media.probe.height) : 0;
  // One click, good result: a wide photo (selected, or the only one) splits; otherwise one slide per photo.
  const wide = !!pc && (selectedStill(p) !== null || stillsOf(p).length === 1) && ratio >= 1.6;
  for (const r of document.querySelectorAll<HTMLInputElement>('input[name="carousel-mode"]')) r.checked = r.value === (wide ? "panorama" : "stills");
  if (wide) $<HTMLInputElement>("#carousel-count").value = String(Math.min(10, Math.max(2, Math.round(ratio * 1.25))));
  $<HTMLInputElement>("#carousel-name").value = baseName(p);
  $("#carousel-folder").textContent = folder;
  $("#carousel-status").textContent = "";
  $("#carousel-reveal").hidden = true;
  renderStrip();
  dlg("carousel-dialog").showModal();
}

async function saveCarousel(): Promise<void> {
  const p = state.snap?.project;
  if (!p) return;
  const nameInput = $<HTMLInputElement>("#carousel-name");
  const name = safeName(nameInput.value).replace(/[.](jpe?g|png)$/i, "");
  if (!name) {
    nameInput.setAttribute("aria-invalid", "true");
    $("#carousel-status").textContent = "Give the slides a name.";
    return nameInput.focus();
  }
  nameInput.removeAttribute("aria-invalid");
  const mode = carouselMode();
  const pano = mode === "panorama" ? panoramaClip(p) : null;
  const go = $<HTMLButtonElement>("#carousel-go");
  go.disabled = true;
  $("#carousel-status").textContent = "Saving slides…";
  try {
    carouselPaths = await api.exportCarousel(`${folder}\\${name}.${photoFormat}`, mode, pano ? { slides: slideCount(), clip: pano.clip, quality: quality() } : { quality: quality() });
    $("#carousel-status").textContent = `Saved ${carouselPaths.length} slides: ${carouselPaths.map((x) => x.split(/[/\\]/).pop()).join(", ")}`;
    $("#carousel-reveal").hidden = false;
  } catch (e) {
    const err = e as { message?: string };
    $("#carousel-status").textContent = err.message ?? "The slides could not be saved.";
  } finally {
    go.disabled = false;
  }
}

// ---- shortcuts ----
function renderShortcuts(): void {
  const q = $<HTMLInputElement>("#sc-search").value.trim().toLowerCase();
  const keys = KEYMAPS[state.keymap].keys;
  const rows = (Object.entries(ACTIONS) as [Action, string][])
    .map(([a, label]) => ({ label, chords: (keys[a] ?? []).map(displayChord) }))
    .filter((r) => !q || r.label.toLowerCase().includes(q) || r.chords.some((c) => c.toLowerCase().includes(q)));
  $("#sc-rows").replaceChildren(
    ...rows.map((r) =>
      h("tr", {}, h("td", {}, r.label), h("td", {}, ...(r.chords.length ? r.chords.flatMap((c, i) => [i ? " or " : "", h("kbd", {}, c)]) : ["Menu only"]))),
    ),
  );
  $("#sc-empty").hidden = rows.length > 0;
}

export function openShortcuts(): void {
  $<HTMLSelectElement>("#sc-keymap").value = state.keymap;
  renderShortcuts();
  dlg("shortcuts-dialog").showModal();
}

// ---- speed ----
let speedFor: string | null = null;

/** Speed for main clip or item `id`: exact presets, or a custom factor rounded to the core's ratio. */
export function openSpeed(id: string, cur: Speed): void {
  speedFor = id;
  const custom = $<HTMLInputElement>("#speed-custom");
  custom.value = String(+(cur.num / cur.den).toFixed(2));
  $<HTMLInputElement>("#speed-pitch").checked = cur.keep_pitch;
  $("#speed-presets").replaceChildren(
    ...SPEEDS.map((s) =>
      h("button", { type: "button", class: "tbtn", "aria-pressed": String(s.num * cur.den === cur.num * s.den), onclick: () => void applySpeed(s.num, s.den) }, s.label),
    ),
  );
  dlg("speed-dialog").showModal();
}

async function applySpeed(num: number, den: number): Promise<void> {
  if (!speedFor) return;
  if (await edit("speed.set", { id: speedFor, num, den, keep_pitch: $<HTMLInputElement>("#speed-pitch").checked })) dlg("speed-dialog").close();
}

// ---- closing the window ----
/** The X with something to lose: save, close without saving, or keep editing (also Esc and the backdrop). */
function askClose({ unsaved, exporting }: CloseAsk): void {
  const name = state.snap?.project.name ?? "";
  $("#h-close").textContent = unsaved ? "Save your changes?" : "Stop the export?";
  $("#close-text").textContent = [unsaved ? `"${name}" has changes that aren't in its project file yet.` : "", exporting ? "An export is still running and will stop." : ""].filter(Boolean).join(" ");
  $("#close-save").hidden = !unsaved;
  $("#close-discard").textContent = unsaved ? "Don't save" : "Stop and close";
  const d = dlg("close-dialog");
  if (d.open) return;
  d.showModal();
  (unsaved ? $("#close-save") : $("[data-close]:not(.dlg__close)", d)).focus();
}

function initClose(): void {
  const d = dlg("close-dialog");
  let answered = false;
  const answer = async (a: "save" | "discard") => {
    answered = true;
    d.close();
    try {
      await api.closeAnswer(a);
    } catch (e) {
      showError(e); // saving failed: the window stays open with everything in it
    }
  };
  $("#close-save").addEventListener("click", () => void answer("save"));
  $("#close-discard").addEventListener("click", () => void answer("discard"));
  d.addEventListener("close", () => {
    if (!answered) void api.closeAnswer("cancel").catch(showError);
    answered = false;
  });
  void api.listen("close-requested", askClose);
}

export function initDialogs(): void {
  initClose();
  $("#speed-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const v = Number($<HTMLInputElement>("#speed-custom").value);
    if (!Number.isFinite(v) || v < 0.1 || v > 10) return;
    const { num, den } = speedRatio(v);
    void applySpeed(num, den);
  });
  $("#about-version").textContent = version;
  // One credits card (D13): it lives in the Welcome footer and moves into About while About is open, so ids, radios and the logo drag stay single.
  const about = dlg("about-dialog");
  const credits = $(".creator");
  const home = credits.parentElement!;
  about.addEventListener("toggle", (e) => ((e as ToggleEvent).newState === "open" ? $(".about", about) : home).append(credits));
  document.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    const open = t.closest<HTMLElement>("[data-open]");
    if (open) dlg(open.dataset.open!).showModal();
    if (t.closest("[data-close]")) t.closest("dialog")?.close();
  });
  // Light dismiss: a click on the backdrop lands on the <dialog> itself, outside its box.
  for (const d of document.querySelectorAll("dialog")) {
    d.setAttribute("closedby", "any");
    d.addEventListener("click", (e) => {
      const r = d.getBoundingClientRect();
      if (e.target === d && (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)) d.close();
    });
  }

  // Export.
  $("#export-form").addEventListener("submit", (e) => {
    e.preventDefault();
    if ($("#export-go").textContent === "Done") {
      exportMode("idle");
      return dlg("export-dialog").close();
    }
    void startExport();
  });
  $("#export-pick").addEventListener("click", async () => {
    try {
      const f = await api.pickFolder();
      if (f) $("#export-folder").textContent = $("#export-folder").title = folder = f;
    } catch (e) {
      showError(e);
    }
  });
  $("#export-all").addEventListener("click", () => {
    update({ markIn: null, markOut: null });
    $("#export-range").hidden = true;
  });
  $("#export-cancel").addEventListener("click", () => {
    if (job) void api.exportCancel(job);
    job = null;
    exportMode("idle");
    $("#export-run").hidden = false;
    $("#export-status").textContent = "Export cancelled. Nothing was saved.";
  });
  $("#export-reveal").addEventListener("click", () => void api.revealPath(lastPath).catch(showError));
  void api.listen("export-progress", ({ job: j, progress }) => {
      if (j !== job) return;
      $<HTMLProgressElement>("#export-progress").value = progress;
      $("#export-status").textContent = `Exporting… ${Math.round(progress)}%`;
    });
  void api.listen("export-done", ({ job: j, path }) => {
      if (j !== job) return;
      job = null;
      lastPath = path;
      $<HTMLProgressElement>("#export-progress").value = 100;
      exportMode("done", `Exported to ${path}`);
    });
  void api.listen("export-failed", ({ job: j, error }) => {
      if (j !== job) return;
      job = null;
      exportMode("failed", `${error.message} Your settings are kept; try again.`);
    });

  // Photos and carousel.
  const fmt = $<HTMLSelectElement>("#photo-format");
  fmt.addEventListener("change", () => (photoFormat = fmt.value === "png" ? "png" : "jpg"));
  $("#carousel-form").addEventListener("change", renderStrip);
  $("#carousel-count").addEventListener("input", renderStrip);
  $("#carousel-form").addEventListener("submit", (e) => {
    e.preventDefault();
    void saveCarousel();
  });
  $("#carousel-pick").addEventListener("click", async () => {
    try {
      const f = await api.pickFolder();
      if (f) $("#export-folder").textContent = $("#export-folder").title = $("#carousel-folder").textContent = $("#carousel-folder").title = folder = f;
    } catch (e) {
      showError(e);
    }
  });
  $("#carousel-reveal").addEventListener("click", () => void (carouselPaths[0] && api.revealPath(carouselPaths[0]).catch(showError)));

  // Shortcuts.
  const sel = $<HTMLSelectElement>("#sc-keymap");
  sel.replaceChildren(...(Object.entries(KEYMAPS) as [KeymapId, { label: string }][]).map(([id, k]) => h("option", { value: id }, k.label)));
  sel.addEventListener("change", () => {
    setKeymap(sel.value as KeymapId);
    renderShortcuts();
  });
  $("#sc-search").addEventListener("input", renderShortcuts);
}
