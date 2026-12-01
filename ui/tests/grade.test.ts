import { describe, expect, it } from "vitest";
import { NEUTRAL_GRADE, TICKS_PER_SECOND as S, type Clip, type Grade, type Project } from "../src/api/types";
import { NO_FRAMING } from "../src/framing";
import { detent, editedGrade, fmt, followsProject, gradeEdit, gridMove, isNeutral, isNeutralFix, mergeParts, partsOf, scopeIds, skinOn, targetClip } from "../src/grade";

const clip = (id: string, grade: Partial<Grade> = {}): Clip => ({ id, media_id: "m", source_in: 0, source_out: 2 * S, grade: { ...structuredClone(NEUTRAL_GRADE), ...grade }, duration: 2 * S, speed: { num: 1, den: 1, keep_pitch: true }, anim: {}, out: null, framing: structuredClone(NO_FRAMING) });
const proj = (main: Clip[], project_grade: Grade | null = null) => ({ timeline: { main, titles: [], music: [], project_grade } }) as unknown as Project;
const warm: Grade = { ...structuredClone(NEUTRAL_GRADE), look: "golden-hour", strength: 0.8 };

describe("grade panel logic", () => {
  const p = proj([clip("a"), clip("b", { look: "silver" }), clip("c")]);

  it("grades the selected main clip, else the one under the playhead", () => {
    expect(targetClip(p, "b", 0)?.id).toBe("b");
    expect(targetClip(p, "title-1", 3 * S)?.id).toBe("b");
    expect(targetClip(p, null, 99 * S)).toBeNull();
  });

  it("scope ids: this clip, or the selection in timeline order", () => {
    const b = p.timeline.main[1]!;
    expect(scopeIds(p, "clip", b, ["c", "a"])).toEqual(["b"]);
    expect(scopeIds(p, "selected", b, ["c", "a", "gone"])).toEqual(["a", "b", "c"]);
    expect(scopeIds(p, "selected", null, ["a"])).toEqual([]);
  });

  it("project scope edits the project grade, or neutral", () => {
    expect(editedGrade(p, "project", null)).toEqual(NEUTRAL_GRADE);
    expect(editedGrade(proj([], warm), "project", null).look).toBe("golden-hour");
    expect(editedGrade(p, "clip", p.timeline.main[1]!).look).toBe("silver");
  });

  it("clips with no look and a neutral fix follow the project look", () => {
    const q = proj([clip("a"), clip("b", { look: "silver" }), clip("c", { fix: { exposure: 1, temp: 0, tint: 0 } })], warm);
    expect(q.timeline.main.map((c) => followsProject(q, c))).toEqual([true, false, false]);
    expect(followsProject(p, p.timeline.main[0]!)).toBe(false);
  });

  it("controls map to parts", () => {
    expect(partsOf({ strength: 1.2 })).toBe("look");
    expect(partsOf({ look: "silver" })).toBe("look");
    expect(partsOf({ fix: NEUTRAL_GRADE.fix })).toBe("fix");
    expect(partsOf({ film: null })).toBe("film");
  });

  it("clip edits send grade.set with parts and the drag id", () => {
    expect(gradeEdit("selected", ["a", "b"], NEUTRAL_GRADE, warm, "look", 7)).toEqual({ name: "grade.set", args: { clip_ids: ["a", "b"], grade: warm, parts: "look", drag: 7 } });
    expect(gradeEdit("clip", [], NEUTRAL_GRADE, warm, "look")).toBeNull();
  });

  it("project edits merge parts and clear a neutral result", () => {
    const e = gradeEdit("project", [], warm, { ...NEUTRAL_GRADE, fix: { exposure: 0.5, temp: 0, tint: 0 } }, "fix");
    expect(e).toEqual({ name: "grade.set_project", args: { grade: { ...warm, fix: { exposure: 0.5, temp: 0, tint: 0 } } } });
    expect(gradeEdit("project", [], warm, NEUTRAL_GRADE, "look", 3)).toEqual({ name: "grade.set_project", args: { grade: null, drag: 3 } });
    expect(isNeutral(NEUTRAL_GRADE)).toBe(true);
  });

  it("paste parts copy only that part", () => {
    const base: Grade = { ...warm, fix: { exposure: 1, temp: 0.2, tint: 0 } };
    const from: Grade = { ...NEUTRAL_GRADE, look: "silver", strength: 1.5, skin_protect: 0 };
    expect(mergeParts(base, from, "look")).toEqual({ ...base, look: "silver", strength: 1.5, skin_protect: 0 });
    expect(mergeParts(base, from, "fix").fix).toEqual(NEUTRAL_GRADE.fix);
    expect(mergeParts(base, from, "all")).toEqual(from);
  });

  it("wheels, curves and LUT are their own parts and stop a clip following the project", () => {
    expect(partsOf({ wheels: {} })).toBe("wheels");
    expect(partsOf({ curves: {} })).toBe("curves");
    const base: Grade = { ...warm, wheels: { lift: [0.1, 0, 0] }, curves: { luma: { points: [[0, 0.1], [1, 1]] } } };
    const from: Grade = { ...NEUTRAL_GRADE, wheels: { gain: [0, 0, 0.2] }, curves: { hue_sat: { points: [[0, 1.2]] } }, lut: { file: { hash: "a".repeat(64), name: "X" } } };
    expect(mergeParts(base, from, "wheels")).toEqual({ ...base, wheels: from.wheels });
    expect(mergeParts(base, from, "curves")).toEqual({ ...base, curves: from.curves });
    expect(mergeParts(base, from, "look")).toEqual({ ...base, look: null, strength: 1, skin_protect: 0.7 });
    const q = proj([clip("a", { wheels: { mid: [0.1, 0.1, 0.1] } }), clip("b", { curves: { r: { points: [[0, 0.2]] } } }), clip("c", { lut: from.lut }), clip("d", { wheels: { lift: [0, 0, 0] } })], warm);
    expect(q.timeline.main.map((c) => followsProject(q, c))).toEqual([false, false, false, true]);
    expect(isNeutral({ ...NEUTRAL_GRADE, curves: { r: { points: [[0, 0.2]] } } })).toBe(false);
  });

  it("strength has a detent at 100 % and stays in 0-150", () => {
    expect([detent(97), detent(103), detent(96), detent(-5), detent(170)]).toEqual([100, 100, 96, 0, 150]);
    expect(fmt.strength(150)).toBe("150 %");
    expect(fmt.exposure(-0.5)).toBe("−0.50 EV");
    expect(fmt.amount(0.25)).toBe("+25");
    expect(fmt.amount(0)).toBe("0");
  });

  it("arrow keys move through the 3-column strip", () => {
    expect(gridMove("ArrowRight", 0, 13, 3)).toBe(1);
    expect(gridMove("ArrowDown", 1, 13, 3)).toBe(4);
    expect(gridMove("ArrowDown", 11, 13, 3)).toBe(12);
    expect(gridMove("ArrowLeft", 0, 13, 3)).toBe(0);
    expect(gridMove("End", 4, 13, 3)).toBe(12);
    expect(gridMove("Enter", 4, 13, 3)).toBeNull();
  });

  it("skin protect comes back at the default or the look's floor; neutral fix", () => {
    expect(skinOn()).toBe(0.7);
    expect(skinOn(null)).toBe(0.7);
    expect(skinOn(0.8)).toBe(0.8);
    expect(skinOn(0.5)).toBe(0.7);
    expect(isNeutralFix(NEUTRAL_GRADE.fix)).toBe(true);
    expect(isNeutralFix({ exposure: 0.1, temp: 0, tint: 0 })).toBe(false);
  });
});
