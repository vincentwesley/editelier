// The Advanced section of the colour panel (D28): colour wheels, tone curves and hue curves. Closed by
// default; built once, sync() only redraws. Drags preview once per frame and land as one undo step.
import type { Curve, Grade, Rgb, Wheels } from "./api/types";
import { canRemove, curveFn, fitPoints, KINDS, movePoint, addPoint, shownPoints, wheelState, wheelValue, WHEEL_MAX, inDisc, type CurveKey, type Pt, type WheelKey } from "./curves";
import { h } from "./dom";

interface Ctx {
  apply: (patch: Partial<Grade>, dragId?: number) => void;
  cur: () => Grade;
  nextDrag: () => number;
  /** Shown at the end of the section (the look-file buttons). */
  foot?: Node;
}

const tok = (el: Element, name: string) => getComputedStyle(el).getPropertyValue(name).trim() || "#888";

/** Sizes a canvas's backing store to its box; null while it isn't laid out (section closed). */
function ctx2d(c: HTMLCanvasElement): CanvasRenderingContext2D | null {
  const r = c.getBoundingClientRect();
  if (!r.width || !r.height) return null;
  const dpr = devicePixelRatio || 1;
  const w = Math.round(r.width * dpr);
  const hgt = Math.round(r.height * dpr);
  if (c.width !== w || c.height !== hgt) [c.width, c.height] = [w, hgt];
  const g = c.getContext("2d");
  g?.setTransform(dpr, 0, 0, dpr, 0, 0);
  return g;
}

/** Runs `fn` at most once per animation frame; flush() runs a pending one now. */
function perFrame(fn: () => void) {
  let raf = 0;
  return {
    run: () => void (raf ||= requestAnimationFrame(() => ((raf = 0), fn()))),
    flush: () => {
      if (!raf) return;
      cancelAnimationFrame(raf);
      raf = 0;
      fn();
    },
  };
}

const arrowStep = (e: KeyboardEvent) => (e.shiftKey ? 5 : e.ctrlKey ? 0.25 : 1);

// ---- colour wheels ----
const WHEEL_SETS: Record<"classic" | "log", [WheelKey, string, string][]> = {
  classic: [
    ["lift", "Shadows", "Lift: colour and level of the darks"],
    ["gamma", "Midtones", "Gamma: colour and level of the middle tones"],
    ["gain", "Highlights", "Gain: colour and level of the brights"],
    ["offset", "Offset", "Shifts every tone together"],
  ],
  log: [
    ["shadow", "Shadows", "Only the darkest tones"],
    ["mid", "Midtones", "Only the middle tones"],
    ["high", "Highlights", "Only the brightest tones"],
    ["offset", "Offset", "Shifts every tone together"],
  ],
};

function wheel(c: Ctx) {
  let key: WheelKey = "lift";
  let label = "";
  let s = { x: 0, y: 0, ring: 0 };
  let dragId: number | null = null;
  const name = h("span", {});
  const canvas = h("canvas", { class: "wheel__disc", tabindex: 0, role: "slider", "aria-roledescription": "colour wheel", title: "Drag to tint, double-click to reset" });
  const ring = h("input", { type: "range", class: "range", min: -0.5, max: 0.5, step: 0.005, title: "Brightness. Double-click to reset" });
  const send = perFrame(() => {
    const w: Wheels = { ...c.cur().wheels, [key]: wheelValue(key, s.x, s.y, s.ring) };
    c.apply({ wheels: w }, dragId ?? undefined);
  });
  const begin = () => (dragId ??= c.nextDrag());
  const end = () => {
    send.flush();
    dragId = null;
  };
  const reset = () => {
    end();
    s = { x: 0, y: 0, ring: 0 };
    draw();
    send.run();
    send.flush();
  };

  function draw(): void {
    ring.value = String(s.ring);
    const amt = Math.round(Math.hypot(s.x, s.y) * 100);
    const hue = Math.round(((Math.atan2(s.y, s.x) * 180) / Math.PI + 360) % 360);
    canvas.setAttribute("aria-valuetext", amt ? `${label}: ${amt} % towards ${hue}°` : `${label}: neutral`);
    const g = ctx2d(canvas);
    if (!g) return;
    const { width } = canvas.getBoundingClientRect();
    const cx = width / 2;
    const r = cx - 6;
    // Hue round the rim from the same maths as the puck, so dragging towards a colour adds that colour.
    const cone = g.createConicGradient(0, cx, cx);
    for (let a = 0; a <= 12; a++) {
      const t = (a / 12) * 2 * Math.PI;
      const d = wheelValue("lift", Math.cos(t), -Math.sin(t), 0);
      const m = Math.max(...d.map(Math.abs)) || 1;
      cone.addColorStop(a / 12, `rgb(${d.map((v) => Math.round(128 + (110 * v) / m)).join(" ")})`);
    }
    g.clearRect(0, 0, width, width);
    g.beginPath();
    g.arc(cx, cx, r, 0, 2 * Math.PI);
    g.fillStyle = cone;
    g.fill();
    const fade = g.createRadialGradient(cx, cx, 0, cx, cx, r);
    fade.addColorStop(0, tok(canvas, "--bg-elev"));
    fade.addColorStop(1, "transparent");
    g.fillStyle = fade;
    g.fill();
    g.strokeStyle = tok(canvas, "--border");
    g.lineWidth = 1;
    g.stroke();
    g.beginPath();
    g.moveTo(cx - 4, cx);
    g.lineTo(cx + 4, cx);
    g.moveTo(cx, cx - 4);
    g.lineTo(cx, cx + 4);
    g.stroke();
    const px = cx + s.x * r;
    const py = cx - s.y * r;
    g.fillStyle = tok(canvas, "--bg");
    g.fillRect(px - 5, py - 5, 10, 10);
    g.strokeStyle = tok(canvas, "--accent");
    g.lineWidth = 2;
    g.strokeRect(px - 5, py - 5, 10, 10);
  }

  let last: { x: number; y: number } | null = null;
  canvas.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || canvas.closest("[data-off]")) return;
    canvas.setPointerCapture(e.pointerId);
    last = { x: e.clientX, y: e.clientY };
    begin();
  });
  canvas.addEventListener("pointermove", (e) => {
    if (!last) return;
    // Relative drag (no jump on click); Shift for fine moves.
    const r = canvas.getBoundingClientRect().width / 2 - 6;
    const k = (e.shiftKey ? 0.25 : 1) / r;
    [s.x, s.y] = inDisc(s.x + (e.clientX - last.x) * k, s.y - (e.clientY - last.y) * k);
    last = { x: e.clientX, y: e.clientY };
    draw();
    send.run();
  });
  const up = () => {
    if (!last) return;
    last = null;
    end();
  };
  canvas.addEventListener("pointerup", up);
  canvas.addEventListener("pointercancel", up);
  canvas.addEventListener("dblclick", reset);
  canvas.addEventListener("keydown", (e) => {
    if (e.key === "Delete" || e.key === "Backspace") return void (e.preventDefault(), reset());
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
    if (!d) return;
    e.preventDefault();
    const k = 0.02 * arrowStep(e);
    [s.x, s.y] = inDisc(s.x + d[0]! * k, s.y + d[1]! * k);
    begin();
    draw();
    send.run();
  });
  canvas.addEventListener("keyup", end);
  canvas.addEventListener("blur", end);
  ring.addEventListener("input", () => {
    s.ring = Number(ring.value);
    begin();
    draw();
    send.run();
  });
  ring.addEventListener("change", end);
  ring.addEventListener("dblclick", () => {
    end();
    s.ring = 0;
    draw();
    send.run();
    send.flush();
  });

  const el = h("div", { class: "wheel" }, h("span", { class: "wheel__name" }, name), canvas, ring);
  return {
    el,
    set(k: WheelKey, l: string, tip: string): void {
      [key, label] = [k, l];
      name.textContent = l;
      el.title = tip;
      canvas.setAttribute("aria-label", `${l} colour (arrow keys to move, Delete to reset)`);
      ring.setAttribute("aria-label", `${l} brightness`);
      const half = WHEEL_MAX[k] / 2;
      [ring.min, ring.max] = [String(-half), String(half)];
    },
    sync(w: Wheels | undefined, off: boolean): void {
      if (dragId === null) s = wheelState(key, w?.[key] as Rgb | undefined);
      ring.disabled = off;
      canvas.tabIndex = off ? -1 : 0;
      draw();
    },
  };
}

// ---- curves ----
const CHANNEL: Partial<Record<CurveKey, string>> = { r: "#ff6b6b", g: "#5fd068", b: "#6fa8ff" };

function curveEditor(c: Ctx, title: string, tabs: [CurveKey, string][]) {
  let key = tabs[0]![0];
  let pts: Pt[] = [];
  let flat = false;
  let sel = -1;
  let added = -1;
  let dragId: number | null = null;
  let grade: Grade | null = null;
  const canvas = h("canvas", { class: "curve__plot", tabindex: 0, title: "Click to add a point, drag to move, double-click a point to remove, double-click empty space to reset" });
  const strip = h("div", { class: "curve__strip", "aria-hidden": "true" });
  const send = perFrame(() => {
    const curve: Curve = { points: fitPoints(key, pts), ...(flat ? { flat } : {}) };
    c.apply({ curves: { ...c.cur().curves, [key]: curve } }, dragId ?? undefined);
  });
  const commit = () => {
    send.run();
    if (dragId === null) send.flush();
  };
  const end = () => {
    send.flush();
    dragId = null;
  };
  const reset = () => {
    end();
    sel = -1;
    c.apply({ curves: { ...c.cur().curves, [key]: { points: [] } } });
  };

  const buttons = tabs.map(([k, label]) =>
    h("button", { type: "button", class: "curve__tab", "aria-pressed": String(k === key), onclick: () => pick(k) }, label),
  );
  function pick(k: CurveKey): void {
    end();
    key = k;
    sel = -1;
    buttons.forEach((b, i) => b.setAttribute("aria-pressed", String(tabs[i]![0] === k)));
    strip.dataset.kind = KINDS[k].periodic ? "hue" : k === "lum_sat" ? "lum" : "";
    load();
  }

  function load(): void {
    const cv = grade?.curves?.[key];
    pts = shownPoints(key, cv);
    flat = !!cv?.flat;
    if (sel >= pts.length) sel = -1;
    draw();
  }

  const label = () => tabs.find(([k]) => k === key)![1];
  function draw(): void {
    canvas.setAttribute("aria-label", `${label()} curve, ${pts.length} points. Arrow keys move the picked point, comma and full stop pick, Delete removes.`);
    const g = ctx2d(canvas);
    if (!g) return;
    const { width: w, height: ht } = canvas.getBoundingClientRect();
    const k = KINDS[key];
    const X = (x: number) => (x / k.span) * w;
    const Y = (y: number) => ht - ((y - k.lo) / (k.hi - k.lo)) * ht;
    g.clearRect(0, 0, w, ht);
    g.strokeStyle = tok(canvas, "--border-soft");
    g.lineWidth = 1;
    g.beginPath();
    for (let i = 1; i < 4; i++) {
      g.moveTo(Math.round((w * i) / 4) + 0.5, 0);
      g.lineTo(Math.round((w * i) / 4) + 0.5, ht);
      g.moveTo(0, Math.round((ht * i) / 4) + 0.5);
      g.lineTo(w, Math.round((ht * i) / 4) + 0.5);
    }
    g.stroke();
    g.setLineDash([3, 3]);
    g.strokeStyle = tok(canvas, "--border");
    g.beginPath();
    g.moveTo(0, Y(k.id(0)));
    g.lineTo(w, Y(k.id(k.span)));
    g.stroke();
    g.setLineDash([]);
    const f = curveFn(key, pts, flat);
    g.strokeStyle = CHANNEL[key] ?? tok(canvas, "--fg");
    g.lineWidth = 2;
    g.beginPath();
    for (let px = 0; px <= w; px += 2) g.lineTo(px, Y(f((px / w) * k.span)));
    g.stroke();
    pts.forEach(([x, y], i) => {
      g.fillStyle = i === sel ? tok(canvas, "--accent") : tok(canvas, "--bg");
      g.fillRect(X(x) - 4, Y(y) - 4, 8, 8);
      g.strokeStyle = tok(canvas, "--accent");
      g.lineWidth = 1.5;
      g.strokeRect(X(x) - 4, Y(y) - 4, 8, 8);
    });
  }

  const at = (e: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    const k = KINDS[key];
    return { x: ((e.clientX - r.left) / r.width) * k.span, y: k.lo + (1 - (e.clientY - r.top) / r.height) * (k.hi - k.lo), r };
  };
  const hit = (e: MouseEvent) => {
    const { r } = at(e);
    const k = KINDS[key];
    return pts.findIndex(([x, y]) => Math.abs(r.left + (x / k.span) * r.width - e.clientX) <= 8 && Math.abs(r.top + (1 - (y - k.lo) / (k.hi - k.lo)) * r.height - e.clientY) <= 8);
  };

  let dragging = false;
  canvas.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || canvas.closest("[data-off]") || e.detail > 1) return;
    added = -1;
    sel = hit(e);
    if (sel < 0) {
      const { x, y } = at(e);
      const a = addPoint(key, pts, x, y);
      if (!a) return;
      [pts, sel, added] = [a.pts, a.i, a.i];
    }
    canvas.setPointerCapture(e.pointerId);
    dragging = true;
    dragId = c.nextDrag();
    draw();
    send.run();
  });
  canvas.addEventListener("pointermove", (e) => {
    if (!dragging || sel < 0) return;
    const { x, y } = at(e);
    pts = movePoint(key, pts, sel, x, y);
    draw();
    send.run();
  });
  const up = () => {
    if (!dragging) return;
    dragging = false;
    end();
  };
  canvas.addEventListener("pointerup", up);
  canvas.addEventListener("pointercancel", up);
  canvas.addEventListener("dblclick", (e) => {
    const i = hit(e);
    // The first click of a double-click on empty space added a point: that's a reset, not a remove.
    if (i < 0 || i === added) return reset();
    if (!canRemove(key, pts.length)) return;
    pts = pts.filter((_, j) => j !== i);
    sel = -1;
    draw();
    commit();
  });
  canvas.addEventListener("keydown", (e) => {
    if (e.key === "," || e.key === ".") {
      e.preventDefault();
      sel = (Math.max(sel, 0) + (e.key === "," ? pts.length - 1 : 1)) % pts.length;
      return draw();
    }
    if (sel < 0) return;
    if ((e.key === "Delete" || e.key === "Backspace") && canRemove(key, pts.length)) {
      e.preventDefault();
      pts = pts.filter((_, j) => j !== sel);
      sel = -1;
      draw();
      return commit();
    }
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
    if (!d) return;
    e.preventDefault();
    const k = KINDS[key];
    const step = 0.01 * arrowStep(e);
    const [x, y] = pts[sel]!;
    pts = movePoint(key, pts, sel, x + d[0]! * step * k.span, y + d[1]! * step * (k.hi - k.lo));
    dragId ??= c.nextDrag();
    draw();
    send.run();
  });
  canvas.addEventListener("keyup", end);
  canvas.addEventListener("blur", end);

  const resetBtn = h("button", { type: "button", class: "tbtn curve__reset", title: `Put the ${title.toLowerCase()} back to straight`, onclick: reset }, "Reset");
  const el = h("div", { class: "curve", role: "group", "aria-label": title }, h("div", { class: "curve__tabs" }, ...buttons), canvas, strip, resetBtn);
  pick(key);
  return {
    el,
    sync(g: Grade, off: boolean): void {
      grade = g;
      if (dragId === null) load();
      else draw();
      canvas.tabIndex = off ? -1 : 0;
      for (const b of [...buttons, resetBtn]) b.disabled = off;
    },
  };
}

/** The Advanced <details> and its sync. */
export function advanced(c: Ctx): { el: HTMLElement; sync: (g: Grade, off: boolean) => void } {
  let mode: "classic" | "log" = "classic";
  let last: { g: Grade; off: boolean } | null = null;
  const wheels = [wheel(c), wheel(c), wheel(c), wheel(c)];
  const setMode = (m: typeof mode) => {
    mode = m;
    WHEEL_SETS[m].forEach(([k, l, tip], i) => wheels[i]!.set(k, l, tip));
    if (last) sync(last.g, last.off);
  };
  const modeOpt = (v: typeof mode, label: string, tip: string) =>
    h("label", { class: "seg__opt", title: tip }, h("input", { type: "radio", name: "adv-wheels", value: v, checked: v === mode, onchange: () => setMode(v) }), h("span", {}, label));
  const tone = curveEditor(c, "Curves", [["luma", "Luma"], ["r", "R"], ["g", "G"], ["b", "B"]]);
  const hue = curveEditor(c, "Hue curves", [
    ["hue_hue", "Hue vs Hue"],
    ["hue_sat", "Hue vs Saturation"],
    ["hue_lum", "Hue vs Luma"],
    ["lum_sat", "Luma vs Saturation"],
  ]);
  setMode("classic");

  const body = h(
    "div",
    { class: "adv" },
    h("h3", { class: "adv__head" }, "Colour wheels"),
    h("fieldset", { class: "seg" }, h("legend", { class: "sr-only" }, "Wheel ranges"), modeOpt("classic", "Classic", "Lift, gamma and gain: broad, overlapping tones"), modeOpt("log", "Log", "Narrow tonal ranges, for fine balance and log footage")),
    h("div", { class: "adv__wheels" }, ...wheels.map((w) => w.el)),
    h("h3", { class: "adv__head" }, "Curves"),
    tone.el,
    h("h3", { class: "adv__head" }, "Hue curves"),
    hue.el,
    c.foot ? h("h3", { class: "adv__head" }, "Look files") : null,
    c.foot ?? null,
  );
  const el = h("details", { class: "looks__more", id: "looks-advanced" }, h("summary", {}, "Advanced"), body);
  // Canvases can't measure themselves while closed: draw on open.
  el.addEventListener("toggle", () => el.open && last && sync(last.g, last.off));

  function sync(g: Grade, off: boolean): void {
    last = { g, off };
    if (off) body.dataset.off = "";
    else delete body.dataset.off;
    if (!el.open) return;
    for (const w of wheels) w.sync(g.wheels, off);
    tone.sync(g, off);
    hue.sync(g, off);
  }
  return { el, sync };
}
