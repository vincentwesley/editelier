// M3 multi-track logic: lanes, keyframe maths, cuts, speed ratios, transitions, and the mock's track/key/mix edits.
import { describe, expect, it } from "vitest";
import { createMock } from "../src/api/mock";
import type { Anim, CommandMap, CommandName, Snapshot, Timeline } from "../src/api/types";
import { cutNear, ease, frameTicks, keyAt, lanes, paramAt, speedRatio, transitionMax } from "../src/model";

async function setup() {
  const b = createMock({ tick: 1 });
  const run = <K extends CommandName>(name: K, args: CommandMap[K]) => b.invoke<Snapshot>("run_command", { name, args });
  await b.invoke("project_new", { name: "T", aspect: "16:9", export_preset: "youtube-1080", keymap: "editelier" });
  const snap = await b.invoke<Snapshot>("import_media", { paths: ["a.mp4", "b.mp4", "song.mp3"] });
  const [a, bb, song] = snap.project.media;
  return { b, run, a: a!, bb: bb!, song: song! };
}

describe("model: lanes", () => {
  it("orders ruler, new-video zone, video tracks top first, main, audio tracks, new-audio zone", () => {
    const tr = (id: string, kind: "video" | "audio") => ({ id, kind, name: id, mix: { gain_db: 0, pan: 0, mute: false, solo: false }, items: [] });
    const tl = { tracks: [tr("v1", "video"), tr("a1", "audio"), tr("v2", "video")] } as unknown as Timeline;
    const ls = lanes(tl);
    expect(ls.map((l) => l.track?.id ?? l.kind)).toEqual(["ruler", "newVideo", "v2", "v1", "main", "a1", "newAudio"]);
    for (let i = 1; i < ls.length; i++) expect(ls[i]!.y).toBe(ls[i - 1]!.y + ls[i - 1]!.h);
  });
});

describe("model: keyframes", () => {
  const anim: Anim = {
    opacity: {
      keys: [
        { t: 0, v: 0, ease: "linear" },
        { t: 100, v: 1, ease: "hold" },
        { t: 200, v: 0.5, ease: "linear" },
      ],
    },
    scale: { fixed: 2 },
  };
  it("interpolates, holds, and falls back to fixed values and defaults", () => {
    expect(paramAt(anim, "opacity", -10)).toBe(0);
    expect(paramAt(anim, "opacity", 50)).toBeCloseTo(0.5);
    expect(paramAt(anim, "opacity", 150)).toBe(1); // hold
    expect(paramAt(anim, "opacity", 500)).toBe(0.5);
    expect(paramAt(anim, "scale", 50)).toBe(2);
    expect(paramAt(anim, "rotation", 50)).toBe(0);
  });
  it("eases stay inside 0..1 and smooth is symmetric", () => {
    expect(ease("in", 0.5)).toBeLessThan(0.5);
    expect(ease("out", 0.5)).toBeGreaterThan(0.5);
    expect(ease("in_out", 0.5)).toBeCloseTo(0.5, 3);
    expect(ease({ bezier: [0, 0, 1, 1] }, 0.3)).toBeCloseTo(0.3, 3);
  });
  it("finds a key within the tolerance only", () => {
    expect(keyAt(anim, "opacity", 103)).toBeNull();
    expect(keyAt(anim, "opacity", 103, 5)?.t).toBe(100);
    expect(keyAt(anim, "scale", 0, 5)).toBeNull();
  });
});

describe("model: cuts, speed, transitions", () => {
  it("picks the cut nearest the playhead", () => {
    const c = (len: number) => ({ source_in: 0, source_out: len }) as never;
    expect(cutNear([c(10)], 5)).toBe(-1);
    expect(cutNear([c(10), c(10), c(10)], 18)).toBe(1);
    expect(cutNear([c(10), c(10), c(10)], 2)).toBe(0);
  });
  it("turns factors into exact ratios with parts 1..100", () => {
    expect(speedRatio(1.5)).toEqual({ num: 3, den: 2 });
    expect(speedRatio(0.25)).toEqual({ num: 1, den: 4 });
    expect(speedRatio(50)).toEqual({ num: 10, den: 1 });
    expect(speedRatio(0.01)).toEqual({ num: 1, den: 10 });
    const r = speedRatio(1 / 3);
    expect(r.num / r.den).toBeCloseTo(1 / 3, 6);
  });
  it("needs spare footage for a transition: none after appending whole clips, some after a split", async () => {
    const { run, a, bb } = await setup();
    await run("timeline.append", { media_id: a.id });
    let snap = await run("timeline.append", { media_id: bb.id });
    expect(transitionMax(snap.project, 0)).toBe(0);
    const f = frameTicks(snap.project.canvas.frame_rate);
    snap = await run("clip.split", { at: 60 * f });
    expect(transitionMax(snap.project, 0)).toBeGreaterThan(10);
    snap = await run("transition.set", { clip_id: snap.project.timeline.main[0]!.id, transition: { kind: "dissolve", duration: 10 * f } });
    expect(snap.project.timeline.main[0]!.out).toMatchObject({ kind: "dissolve", duration: 10 * f });
  });
});

describe("mock: multi-track edits", () => {
  it("adds a track, moves an item onto it, keys it, sets speed and the mixer", async () => {
    const { run, a, bb } = await setup();
    await run("timeline.append", { media_id: a.id });
    let snap = await run("track.add", { kind: "video" });
    const v1 = snap.project.timeline.tracks.find((t) => t.kind === "video")!;
    snap = await run("item.add", { track_id: v1.id, media_id: bb.id, start: 0 });
    const item = snap.project.timeline.tracks.find((t) => t.id === v1.id)!.items[0]!;
    snap = await run("track.add", { kind: "video" });
    const v2 = snap.project.timeline.tracks.filter((t) => t.kind === "video").find((t) => t.id !== v1.id)!;
    snap = await run("item.move", { item_id: item.id, start: 0, track_id: v2.id });
    expect(snap.project.timeline.tracks.find((t) => t.id === v2.id)!.items.map((i) => i.id)).toEqual([item.id]);

    snap = await run("key.set", { target: item.id, prop: "opacity", t: item.key_base, v: 0.5 });
    const moved = snap.project.timeline.tracks.find((t) => t.id === v2.id)!.items[0]!;
    expect(keyAt(moved.anim, "opacity", item.key_base)?.v).toBe(0.5);
    snap = await run("key.remove", { target: item.id, prop: "opacity", t: item.key_base });
    expect(snap.project.timeline.tracks.find((t) => t.id === v2.id)!.items[0]!.anim.opacity).toEqual({ fixed: 0.5 }); // last key kept as the value, like the core

    snap = await run("speed.set", { id: item.id, num: 2, den: 1, keep_pitch: true });
    const fast = snap.project.timeline.tracks.find((t) => t.id === v2.id)!.items[0]!;
    expect(fast.speed).toEqual({ num: 2, den: 1, keep_pitch: true });
    expect(fast.duration).toBeLessThan(item.duration);

    snap = await run("mix.set", { track_id: v2.id, mix: { gain_db: -6, pan: 0.5, mute: false, solo: true } });
    expect(snap.project.timeline.tracks.find((t) => t.id === v2.id)!.mix).toEqual({ gain_db: -6, pan: 0.5, mute: false, solo: true });
    await expect(run("mix.set", { track_id: v2.id, mix: { gain_db: 99, pan: 0, mute: false, solo: false } })).rejects.toBeTruthy();

    snap = await run("track.set_lock", { track_id: v2.id, locked: true });
    expect(snap.project.timeline.tracks.map((t) => [t.id, t.locked])).toEqual([[v1.id, false], [v2.id, true]]);
    expect(snap.undo_label).toBe("Track lock");
    await expect(run("track.set_lock", { track_id: "gone", locked: true })).rejects.toBeTruthy();

    snap = await run("track.remove", { track_id: v1.id });
    expect(snap.project.timeline.tracks.some((t) => t.id === v1.id)).toBe(false);
  });
});
