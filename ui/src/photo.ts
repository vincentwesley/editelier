// Photos in the editor (D27): the Inspector's "Crop & framing" section and the on-picture crop editor.
// The native preview can't be drawn over (airspace, D1), so the crop editor hides it and shows the clip's
// unframed, graded picture in HTML with a draggable box; numeric fields in the Inspector are the keyboard way.
import * as api from "./api/commands";
import type { Ease, Framing, FramingSource, MediaRef, Rect } from "./api/types";
import { $, announce, h } from "./dom";
import { CROP_ASPECTS, cropFromPercent, DEFAULT_PAN, dragCrop, fitAspect, FULL, type Handle, isIdentity, NO_FRAMING, panParams, panRect, ratioOf, shownRect, type Size } from "./framing";
import { EASES } from "./model";
import { edit, state } from "./state";
import { showError } from "./toast";

/** A picture clip the section edits: a main clip or a video item. */
export interface FrameTarget {
  id: string;
  framing: Framing;
  media: MediaRef;
}

const sizeOf = (m: MediaRef): Size => ({ w: Math.max(1, m.probe.width), h: Math.max(1, m.probe.height) });
const set = (id: string, framing: Framing) => void edit("framing.set", { clip_id: id, framing });
const pct = (v: number) => Math.round(v * 1000) / 10;

// <details> stay open across Inspector re-renders.
const open = { exact: false, pan: false };

function numberField(id: string, label: string, value: number, min: number, max: number, step: number, commit: (v: number) => void): HTMLElement {
  return h(
    "label",
    { class: "field" },
    h("span", {}, label),
    h("input", { id, class: "hs-input", type: "number", min, max, step, value, inputmode: "decimal", onchange: (e: Event) => commit(Number((e.target as HTMLInputElement).value)) }),
  );
}

function range(id: string, label: string, value: number, min: number, max: number, step: number, fmt: (v: number) => string, commit: (v: number) => void): HTMLElement {
  return h(
    "div",
    { class: "field" },
    h("span", {}, h("label", { for: id }, label), h("output", { id: `${id}-out`, for: id, class: "mono" }, fmt(value))),
    h("input", {
      id,
      type: "range",
      class: "range",
      min,
      max,
      step,
      value,
      oninput: (e: Event) => ($(`#${id}-out`).textContent = fmt(Number((e.target as HTMLInputElement).value))),
      onchange: (e: Event) => commit(Number((e.target as HTMLInputElement).value)),
    }),
  );
}

/** Inspector section: aspect presets, straighten and Save photo up front; exact numbers and pan/zoom one click away. */
export function framingSection(t: FrameTarget): HTMLElement {
  const f = t.framing;
  const size = sizeOf(t.media);
  const still = t.media.kind === "image";
  const deg = (v: number) => `${v > 0 ? "+" : ""}${v.toFixed(1)}°`;
  const zoomPct = (v: number) => `${Math.round(v)} %`;
  const aspects = h(
    "fieldset",
    { class: "seg" },
    h("legend", {}, "Shape"),
    ...CROP_ASPECTS.map((a) =>
      h(
        "label",
        { class: "seg__opt" },
        h("input", {
          type: "radio",
          name: "crop-aspect",
          value: a.id,
          checked: a.id === f.aspect,
          onchange: () => set(t.id, { ...f, aspect: a.id, crop: a.ratio === null ? f.crop : fitAspect(FULL, a.ratio, size) }),
        }),
        h("span", {}, a.label),
      ),
    ),
  );
  const editing = cropping === t.id;
  const kids: (HTMLElement | null)[] = [
    h("h4", {}, "Crop & framing"),
    aspects,
    range("in-straighten", "Straighten", f.angle, -45, 45, 0.5, deg, (v) => set(t.id, { ...f, angle: v })),
    h(
      "div",
      { class: "row" },
      h("button", { type: "button", class: "tbtn", id: "crop-edit", "aria-pressed": String(editing), onclick: () => (cropping === t.id ? closeCropEditor() : void openCropEditor(t)) }, editing ? "Done cropping" : "Crop on the picture"),
      isIdentity(f) ? null : h("button", { type: "button", class: "tbtn", id: "crop-reset", onclick: () => set(t.id, structuredClone(NO_FRAMING)) }, "Reset"),
      still ? h("button", { type: "button", class: "tbtn", "data-action": "savePhoto" }, "Save photo") : null,
    ),
  ];

  const [x, y, w, hh] = f.crop;
  const exact = h(
    "details",
    { class: "looks__more", open: open.exact, ontoggle: (e: Event) => (open.exact = (e.target as HTMLDetailsElement).open) },
    h("summary", {}, "Exact crop"),
    h(
      "div",
      { class: "crop-nums" },
      ...(
        [
          ["in-crop-x", "Left %", x],
          ["in-crop-y", "Top %", y],
          ["in-crop-w", "Width %", w],
          ["in-crop-h", "Height %", hh],
        ] as const
      ).map(([id, label, v], i) =>
        numberField(id, label, pct(v), i < 2 ? 0 : 2, i < 2 ? 98 : 100, 0.1, () => {
          const n = (k: string) => Number($<HTMLInputElement>(`#in-crop-${k}`).value);
          set(t.id, { ...f, crop: cropFromPercent(n("x"), n("y"), n("w"), n("h")) });
        }),
      ),
    ),
  );

  const pan = f.pan;
  const panKids: (HTMLElement | null)[] = [
    h("summary", {}, "Slow pan & zoom"),
    h(
      "label",
      { class: "field field--check" },
      h("input", { type: "checkbox", id: "in-pan", class: "hs-check", checked: !!pan, onchange: (e: Event) => set(t.id, { ...f, pan: (e.target as HTMLInputElement).checked ? DEFAULT_PAN() : null }) }),
      h("span", {}, "Move slowly across the picture"),
    ),
  ];
  if (pan) {
    const ends = [
      ["from", "Start", panParams(pan.from)],
      ["to", "End", panParams(pan.to)],
    ] as const;
    for (const [key, label, v] of ends) {
      const put = (patch: Partial<typeof v>) => {
        const n = { ...v, ...patch };
        set(t.id, { ...f, pan: { ...pan, [key]: panRect(n.zoom, n.px, n.py) } });
      };
      panKids.push(
        h("p", { class: "muted" }, label),
        range(`in-pan-${key}-zoom`, "Zoom", v.zoom * 100, 100, 300, 5, zoomPct, (z) => put({ zoom: z / 100 })),
        range(`in-pan-${key}-x`, "Left to right", v.px * 100, -100, 100, 5, (p) => `${Math.round(p)}`, (p) => put({ px: p / 100 })),
        range(`in-pan-${key}-y`, "Top to bottom", v.py * 100, -100, 100, 5, (p) => `${Math.round(p)}`, (p) => put({ py: p / 100 })),
      );
    }
    panKids.push(
      h(
        "label",
        { class: "field" },
        h("span", {}, "Easing"),
        h(
          "select",
          { id: "in-pan-ease", class: "hs-select", onchange: (e: Event) => set(t.id, { ...f, pan: { ...pan, ease: (e.target as HTMLSelectElement).value as Ease } }) },
          ...EASES.filter((e) => e.id !== "hold").map((e) => h("option", { value: e.id, selected: e.id === pan.ease }, e.label)),
        ),
      ),
    );
  }
  const panBox = h("details", { class: "looks__more", open: open.pan || !!pan, ontoggle: (e: Event) => (open.pan = (e.target as HTMLDetailsElement).open) }, ...panKids);
  kids.push(exact, panBox);
  return h("section", { class: "insp-sec", "aria-label": "Crop and framing" }, ...kids.filter((k): k is HTMLElement => !!k));
}

// ---- crop editor (in the viewer, over the hidden native preview) ----
let cropping: string | null = null;
let src: FramingSource | null = null;
let live: Rect = [...FULL];

const stage = () => $("#crop-stage");

function targetOf(id: string): FrameTarget | null {
  const p = state.snap?.project;
  if (!p) return null;
  const c = p.timeline.main.find((x) => x.id === id);
  const it = c ? null : p.timeline.tracks.flatMap((t) => t.items).find((i) => i.id === id && i.kind === "clip");
  const media = p.media.find((m) => m.id === (c?.media_id ?? it?.media_id));
  if (!media || (!c && !it)) return null;
  return { id, media, framing: c?.framing ?? it?.framing ?? structuredClone(NO_FRAMING) };
}

function layout(): void {
  if (!src) return;
  const box = stage().getBoundingClientRect();
  const frame = $("#crop-frame");
  const k = Math.min((box.width - 24) / src.width, (box.height - 72) / src.height);
  frame.style.width = `${Math.max(1, src.width * k)}px`;
  frame.style.height = `${Math.max(1, src.height * k)}px`;
}

function place(el: HTMLElement, r: Rect): void {
  el.style.left = `${r[0] * 100}%`;
  el.style.top = `${r[1] * 100}%`;
  el.style.width = `${r[2] * 100}%`;
  el.style.height = `${r[3] * 100}%`;
}

function draw(t: FrameTarget): void {
  const size = src ? { w: src.width, h: src.height } : sizeOf(t.media);
  const f = { ...t.framing, crop: live };
  $("#crop-img").style.transform = `rotate(${f.angle}deg)`;
  place($("#crop-box"), fitAspect(live, ratioOf(f.aspect), size));
  const shown = $("#crop-shown");
  shown.hidden = f.angle === 0;
  place(shown, shownRect(f, size));
}

export async function openCropEditor(t: FrameTarget): Promise<void> {
  cropping = t.id;
  live = [...t.framing.crop];
  $("#preview").hidden = true;
  stage().hidden = false;
  stage().classList.add("is-loading");
  document.dispatchEvent(new Event("editelier:layout"));
  editButton(true);
  try {
    src = await api.framingSource(t.id, state.playhead);
    if (cropping !== t.id) return;
    $<HTMLImageElement>("#crop-img").src = src.url;
    layout();
    draw(t);
    announce("Crop on the picture: drag the box or its corners. Escape when done.");
  } catch (e) {
    showError(e);
    closeCropEditor();
  } finally {
    stage().classList.remove("is-loading");
  }
}

export function closeCropEditor(): void {
  if (!cropping) return;
  cropping = null;
  src = null;
  stage().hidden = true;
  $("#preview").hidden = false;
  $<HTMLImageElement>("#crop-img").removeAttribute("src");
  editButton(false);
  document.dispatchEvent(new Event("editelier:layout"));
}

function editButton(on: boolean): void {
  const b = document.getElementById("crop-edit");
  if (!b) return;
  b.setAttribute("aria-pressed", String(on));
  b.textContent = on ? "Done cropping" : "Crop on the picture";
}

/** Keeps the editor in step with the project: closes it when its clip goes away or another is selected. */
export function syncCropEditor(): void {
  if (!cropping) return;
  const t = targetOf(cropping);
  if (!t || state.selection !== cropping) return closeCropEditor();
  live = [...t.framing.crop];
  draw(t);
}

export function initCropEditor(): void {
  const frame = $("#crop-frame");
  frame.replaceChildren(
    h("img", { id: "crop-img", alt: "", draggable: "false" }),
    h("div", { class: "crop__shown", id: "crop-shown", hidden: true, "aria-hidden": "true" }),
    h("div", { class: "crop__box", id: "crop-box", "aria-hidden": "true" }, ...(["nw", "n", "ne", "e", "se", "s", "sw", "w"] as const).map((k) => h("span", { class: `crop__h crop__h--${k}`, "data-h": k }))),
  );
  new ResizeObserver(layout).observe(stage());
  $("#crop-done").addEventListener("click", closeCropEditor);
  stage().addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      closeCropEditor();
    }
  });

  let drag: { handle: Handle; x: number; y: number; start: Rect; t: FrameTarget } | null = null;
  frame.addEventListener("pointerdown", (e) => {
    const t = cropping ? targetOf(cropping) : null;
    if (!t || !src) return;
    const el = e.target as HTMLElement;
    const handle = (el.dataset.h as Handle | undefined) ?? (el.closest("#crop-box") ? "move" : null);
    if (!handle) return;
    e.preventDefault();
    frame.setPointerCapture(e.pointerId);
    drag = { handle, x: e.clientX, y: e.clientY, start: fitAspect(live, ratioOf(t.framing.aspect), { w: src.width, h: src.height }), t };
  });
  frame.addEventListener("pointermove", (e) => {
    if (!drag || !src) return;
    const r = frame.getBoundingClientRect();
    live = dragCrop(drag.start, drag.handle, (e.clientX - drag.x) / r.width, (e.clientY - drag.y) / r.height, ratioOf(drag.t.framing.aspect), { w: src.width, h: src.height });
    draw(drag.t);
  });
  const end = () => {
    if (!drag) return;
    const { t, start } = drag;
    drag = null;
    if (live.some((v, i) => Math.abs(v - start[i]!) > 1e-6)) set(t.id, { ...t.framing, crop: live });
  };
  frame.addEventListener("pointerup", end);
  frame.addEventListener("pointercancel", end);
}
