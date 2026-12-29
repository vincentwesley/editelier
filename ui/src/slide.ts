// Range sliders that show their effect while you drag: every step sends an edit (latest wins while one is
// in flight), and one gesture shares one `drag` number, so it is one undo step. Panels rebuild on every
// edit, which would pull the slider out from under the pointer, so they wait while `sliding()`.
import { $, h } from "./dom";

type Commit = (v: number, drag: number) => unknown;

interface Gesture {
  input: HTMLInputElement;
  drag: number;
  commit: Commit;
  sent: number | null;
  next: number | null;
  busy: boolean;
  ended: boolean;
}

let seq = Date.now();
let active: Gesture | null = null;
const settled = new Set<() => void>();

/** A new gesture number: edits that share it are one undo step. */
export const nextDrag = () => ++seq;
/** A slider is being dragged, or its last edit is still on its way. */
export const sliding = () => active !== null;
/** Runs after each slider gesture, for panels that waited. */
export const onSettled = (fn: () => void) => void settled.add(fn);

function push(g: Gesture, v: number): void {
  if (g.busy) return void (g.next = v);
  if (v === g.sent) return;
  g.busy = true;
  g.sent = v;
  void Promise.resolve(g.commit(v, g.drag)).finally(() => {
    g.busy = false;
    const n = g.next;
    g.next = null;
    if (n !== null && n !== g.sent) push(g, n);
    else if (g.ended) settle(g);
  });
}

function settle(g: Gesture): void {
  if (active !== g) return; // the next gesture has begun; it settles for both
  active = null;
  settled.forEach((fn) => fn());
}

function end(g: Gesture): void {
  if (g.ended) return;
  g.ended = true;
  removeEventListener("pointerup", release, true);
  removeEventListener("pointercancel", release, true);
  if (!g.busy) settle(g);
}
// `change` doesn't fire when a drag comes back to where it started, so letting go ends it too.
function release(): void {
  if (active) end(active);
}

/** A slider with id `id` whose readout is `#<id>-out`. `commit` sends the value; return its promise. */
export function range(o: { id: string; min: number; max: number; step: number; value: number; show: (v: number) => string; commit: Commit; disabled?: boolean; title?: string | null }): HTMLInputElement {
  const input = h("input", { id: o.id, type: "range", class: "range", min: o.min, max: o.max, step: o.step, value: o.value, disabled: o.disabled ?? false, title: o.title ?? null });
  let last = Number(input.value);
  const send = () => {
    const v = (last = Number(input.value));
    $(`#${o.id}-out`).textContent = o.show(v);
    if (active?.input !== input || active.ended) {
      active = { input, drag: nextDrag(), commit: o.commit, sent: null, next: null, busy: false, ended: false };
      addEventListener("pointerup", release, true);
      addEventListener("pointercancel", release, true);
    }
    push(active, v);
  };
  const stop = () => active?.input === input && end(active);
  input.addEventListener("input", send);
  input.addEventListener("change", () => {
    // Tools that set the value and only say `change` still count.
    if (Number(input.value) !== last) send();
    stop();
  });
  input.addEventListener("blur", stop);
  return input;
}
