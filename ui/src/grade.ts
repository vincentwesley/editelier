// Looks panel logic without the DOM (D24): which clip is graded, what each control sends to the core.
import { NEUTRAL_GRADE, type Clip, type CommandMap, type Grade, type GradeParts, type Project, type Ticks } from "./api/types";
import { isNeutralCurves, isNeutralWheels } from "./curves";
import { mainIndexAt, mainStarts } from "./model";

export type Scope = "clip" | "selected" | "project";

/** The clip the panel grades: the selected main clip, else the one under the playhead. */
export function targetClip(p: Project, selection: string | null, playhead: Ticks): Clip | null {
  const main = p.timeline.main;
  return main.find((c) => c.id === selection) ?? main[mainIndexAt(main, mainStarts(main), playhead)] ?? null;
}

/** Main clips a clip-scope edit touches: the target plus any Ctrl-clicked extras ("Selected"). */
export function scopeIds(p: Project, scope: Scope, target: Clip | null, picked: string[]): string[] {
  if (!target) return [];
  if (scope !== "selected") return [target.id];
  const ids = new Set([target.id, ...picked]);
  return p.timeline.main.filter((c) => ids.has(c.id)).map((c) => c.id);
}

const sameFix = (a: Grade["fix"], b: Grade["fix"]) => a.exposure === b.exposure && a.temp === b.temp && a.tint === b.tint;
export const isNeutralFix = (f: Grade["fix"]) => sameFix(f, NEUTRAL_GRADE.fix);
/** No look and nothing else set (core `follows_project`): wheels, curves and LUT count. */
const isPlain = (g: Grade) => g.look === null && sameFix(g.fix, NEUTRAL_GRADE.fix) && isNeutralWheels(g.wheels) && isNeutralCurves(g.curves) && !g.lut;
export const isNeutral = (g: Grade) => isPlain(g) && g.film === null;

/** The grade the controls show and edit for a scope. */
export const editedGrade = (p: Project, scope: Scope, target: Clip | null): Grade =>
  structuredClone(scope === "project" ? (p.timeline.project_grade ?? NEUTRAL_GRADE) : (target?.grade ?? NEUTRAL_GRADE));

/** A clip with no look, a neutral fix and no wheels, curves or LUT shows the project look (D24). */
export const followsProject = (p: Project, c: Clip) => !!p.timeline.project_grade && isPlain(c.grade);

/** Which part of a grade a control changes (paste picks its own). */
export function partsOf(patch: Partial<Grade>): GradeParts {
  if ("fix" in patch) return "fix";
  if ("film" in patch) return "film";
  if ("lut" in patch) return "lut";
  if ("wheels" in patch) return "wheels";
  if ("curves" in patch) return "curves";
  return "look";
}

/** `base` with `parts` taken from `from` (the project-scope paste, mirroring the core's set_grade parts). */
export function mergeParts(base: Grade, from: Grade, parts: GradeParts): Grade {
  if (parts === "all") return structuredClone(from);
  const g = structuredClone(base);
  if (parts === "fix") g.fix = { ...from.fix };
  else if (parts === "film") g.film = structuredClone(from.film);
  else if (parts === "lut") g.lut = structuredClone(from.lut ?? null);
  else if (parts === "wheels") g.wheels = structuredClone(from.wheels ?? {});
  else if (parts === "curves") g.curves = structuredClone(from.curves ?? {});
  else Object.assign(g, { look: from.look, strength: from.strength, skin_protect: from.skin_protect });
  return g;
}

type Edit = { name: "grade.set"; args: CommandMap["grade.set"] } | { name: "grade.set_project"; args: CommandMap["grade.set_project"] };

/** The command for applying `grade`'s `parts` in a scope; a neutral project grade clears it. */
export function gradeEdit(scope: Scope, ids: string[], base: Grade, grade: Grade, parts: GradeParts, drag?: number): Edit | null {
  const d = drag === undefined ? {} : { drag };
  if (scope === "project") {
    const g = mergeParts(base, grade, parts);
    return { name: "grade.set_project", args: { grade: isNeutral(g) ? null : g, ...d } };
  }
  if (!ids.length) return null;
  return { name: "grade.set", args: { clip_ids: ids, grade, parts, ...d } };
}

/** Skin protect when the chip turns it back on: the default, or the look's own floor if higher. */
export const skinOn = (floor?: number | null) => Math.max(NEUTRAL_GRADE.skin_protect, floor ?? 0);

/** Strength slider value (0-150) with a soft detent at 100 %. */
export const detent = (pct: number) => (Math.abs(pct - 100) <= 3 ? 100 : Math.max(0, Math.min(150, Math.round(pct))));

const signed = (v: number, digits = 0) => `${v > 0 ? "+" : v < 0 ? "−" : ""}${Math.abs(v).toFixed(digits)}`;
export const fmt = {
  strength: (pct: number) => `${Math.round(pct)} %`,
  exposure: (ev: number) => `${signed(ev, 2)} EV`,
  /** temp / tint -1..1 shown as -100..100. */
  amount: (v: number) => signed(Math.round(v * 100)),
};

/** Next index in a grid of `cols` columns for an arrow key, clamped to the ends; null for other keys. */
export function gridMove(key: string, i: number, n: number, cols: number): number | null {
  const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -cols, ArrowDown: cols, Home: -n, End: n }[key];
  if (step === undefined) return null;
  return Math.max(0, Math.min(n - 1, i + step));
}
