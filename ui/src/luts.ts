// LUT store in the UI (D28): the imported .cube list, the Import flow, a LUT picker, and the toast for LUTs a
// project uses that aren't imported here. Projects reference LUTs by hash; the shell owns the files.
import * as api from "./api/commands";
import type { LutInfo, LutRef } from "./api/types";
import { h } from "./dom";
import { state, subscribe } from "./state";
import { showError, toast } from "./toast";

let list: LutInfo[] = [];
const listeners = new Set<() => void>();

export const luts = (): readonly LutInfo[] => list;

/** Called after the list changes (import). */
export function onLutsChange(cb: () => void): void {
  listeners.add(cb);
}

export async function refreshLuts(): Promise<void> {
  try {
    list = await api.lutList();
  } catch (e) {
    return showError(e);
  }
  listeners.forEach((cb) => cb());
}

/** Native picker (.cube) -> store. Resolves the imported LUT, or null when cancelled or refused. */
export async function importLut(): Promise<LutRef | null> {
  try {
    const path = await api.pickLut();
    if (!path) return null;
    const info = await api.lutImport(path);
    await refreshLuts();
    toast(`LUT added: ${info.name}`, { kind: "ok", ms: 2500 });
    return { hash: info.hash, name: info.name };
  } catch (e) {
    showError(e);
    return null;
  }
}

/** A select of None + the imported LUTs (camera-log ones first when `input`); a referenced LUT that isn't
 * imported stays listed as missing so the control shows the truth. */
export function lutSelect(attrs: { id: string; label: string; current: LutRef | null; input?: boolean; disabled?: boolean; onpick: (r: LutRef | null) => void }): HTMLSelectElement {
  const sorted = attrs.input ? [...list].sort((a, b) => Number(b.kind === "input") - Number(a.kind === "input")) : list;
  const cur = attrs.current;
  const missing = cur && !list.some((l) => l.hash === cur.hash);
  return h(
    "select",
    {
      id: attrs.id,
      class: "hs-select",
      "aria-label": attrs.label,
      disabled: !!attrs.disabled,
      onchange: (e: Event) => {
        const hash = (e.target as HTMLSelectElement).value;
        const l = list.find((x) => x.hash === hash);
        attrs.onpick(l ? { hash: l.hash, name: l.name } : null);
      },
    },
    h("option", { value: "", selected: !cur }, "None"),
    ...sorted.map((l) => h("option", { value: l.hash, selected: l.hash === cur?.hash }, l.name)),
    missing ? h("option", { value: cur.hash, selected: true, disabled: true }, `${cur.name} (missing)`) : null,
  );
}

export function initLuts(): void {
  void refreshLuts();
  let shown: string | null = null;
  subscribe(() => {
    const p = state.snap?.project;
    if (!p || p.id === shown) return;
    shown = p.id;
    const missing = p.missing_luts ?? [];
    if (missing.length)
      toast(`Missing LUT${missing.length > 1 ? "s" : ""}: ${missing.join(", ")}. Those grades show without it until you import the file again.`, { kind: "warn", ms: 0 });
  });
}
