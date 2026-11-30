// M3 multi-track in the real app: add tracks, drop a clip on track 1, drag it to track 2, keyframe it,
// split + transition on the main track, speed dialog, and a mixer fader. Edits go through the UI;
// the agent only imports media, seeks and reads snapshots.
import { join } from "node:path";
import { browser, $, expect } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { MEDIA } from "../wdio.conf.mjs";
import { axe, key, tl, until } from "./helpers.mjs";

let agent;
const S = 254_016_000_000;
// Lane y centres (model.ts LANE): ruler 28, new-video zone 36, video tracks 40 each (top track first), then main.
const laneY = (videoIndexFromTop) => 28 + 36 + 40 * videoIndexFromTop + 20;
const videoTracks = async () => (await tl(agent)).tracks.filter((t) => t.kind === "video");

async function seek(ticks) {
  await agent.call("seek", { ticks });
  await browser.pause(200);
}

/** Canvas point in viewport pixels. */
async function at(x, y) {
  const r = await browser.execute(() => document.getElementById("tl-canvas").getBoundingClientRect().toJSON());
  return { x: Math.round(r.left + x), y: Math.round(r.top + y) };
}

/** A real pointer gesture on the timeline canvas (path of canvas points). */
async function pointer(...pts) {
  const abs = [];
  for (const [x, y] of pts) abs.push(await at(x, y));
  let a = browser.action("pointer", { parameters: { pointerType: "mouse" } }).move({ ...abs[0], origin: "viewport" }).down({ button: 0 });
  for (const p of abs.slice(1)) a = a.move({ ...p, origin: "viewport", duration: 50 });
  await a.up({ button: 0 }).perform();
}

/** Sets a range/select like a person would (value, then change). */
const setValue = (sel, v) =>
  browser.execute(
    (s, val) => {
      const el = document.querySelector(s);
      el.value = String(val);
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
    },
    sel,
    v,
  );

describe("Editelier multi-track (M3)", () => {
  before(async () => {
    agent = await connect();
  });
  after(() => agent?.close());

  it("opens a project with two main clips", async () => {
    await $("label.fmt*=YouTube video").click();
    await $("#new-project button[type=submit]").click();
    await expect($("#editor")).toBeDisplayed();
    await agent.call("import_media", { paths: ["a.mp4", "b.mp4", "c.mp4", "tone.wav"].map((f) => join(MEDIA, f)) });
    await until(async () => (await browser.execute(() => document.querySelectorAll("#bin-list > li").length)) === 4, "4 media in the bin", 60_000);
    for (const n of ["a.mp4", "b.mp4"]) await $(`button[aria-label="Add ${n} to the timeline"]`).click();
    await until(async () => (await tl(agent)).main.length === 2, "2 main clips");
  });

  it("adds a track (button) and drops a clip on it", async () => {
    await $('button[data-action="addVideoTrack"]').click();
    await until(async () => (await videoTracks()).length === 1, "1 video track");
    // HTML drag and drop from the bin (WebDriver has no native DnD): same events the webview fires.
    await browser.execute((y) => {
      const src = [...document.querySelectorAll("#bin-list .bin__item")].find((b) => b.textContent.includes("c.mp4"));
      const dt = new DataTransfer();
      src.dispatchEvent(new DragEvent("dragstart", { bubbles: true, dataTransfer: dt }));
      const r = document.getElementById("tl-canvas").getBoundingClientRect();
      const o = { bubbles: true, cancelable: true, dataTransfer: dt, clientX: r.left + 40, clientY: r.top + y };
      const sc = document.getElementById("tl-scroll");
      sc.dispatchEvent(new DragEvent("dragover", o));
      sc.dispatchEvent(new DragEvent("drop", o));
      src.dispatchEvent(new DragEvent("dragend", { bubbles: true, dataTransfer: dt }));
    }, laneY(0));
    await until(async () => (await videoTracks())[0].items.length === 1, "clip on track 1");
  });

  it("adds track 2 by key and drags the clip onto it", async () => {
    await key("Control", "Alt", "t");
    await until(async () => (await videoTracks()).length === 2, "2 video tracks");
    // Track 2 is the top lane now, track 1 below it.
    await pointer([60, laneY(1)], [66, laneY(1)], [66, laneY(0)], [66, laneY(0)]);
    await until(async () => {
      const [t1, t2] = await videoTracks();
      return t1.items.length === 0 && t2.items.length === 1;
    }, "clip moved to track 2");
  });

  it("adds an opacity keyframe at the playhead from the Inspector", async () => {
    const item = (await videoTracks())[1].items[0];
    await seek(item.start + S);
    await until(async () => (await $("#in-opacity-key").getAttribute("disabled")) === null, "keyframe button enabled");
    await $("#in-opacity-key").click();
    await until(async () => (await videoTracks())[1].items[0].anim.opacity?.keys?.length === 1, "opacity keyframe");
    await expect($("#in-opacity-key")).toHaveAttribute("aria-pressed", "true");
    await setValue("#in-opacity-ease", "in_out");
    await until(async () => (await videoTracks())[1].items[0].anim.opacity.keys[0].ease === "in_out", "keyframe easing");
  });

  it("splits a main clip, adds a transition (Ctrl+D) and sets its kind and length", async () => {
    // Click the empty new-audio zone to clear the selection, so the split hits the main track.
    const h = await browser.execute(() => document.getElementById("tl-canvas").getBoundingClientRect().height);
    await pointer([300, h - 10]);
    const main = (await tl(agent)).main;
    await seek((main[0].source_out - main[0].source_in) / 2);
    await key("s");
    await until(async () => (await tl(agent)).main.length === 3, "split -> 3 clips");
    await key("Control", "d");
    await until(async () => (await tl(agent)).main[0].out?.kind === "dissolve", "dissolve on the cut");
    await setValue("#in-tr-kind", "dip_black");
    await until(async () => (await tl(agent)).main[0].out?.kind === "dip_black", "dip to black");
    const f = (await tl(agent)).main[0].out.duration / Number(await $("#in-tr-dur").getValue());
    await setValue("#in-tr-dur", 4);
    await until(async () => Math.round((await tl(agent)).main[0].out.duration / f) === 4, "4-frame transition");
  });

  it("sets speed from the dialog (Ctrl+R): 0.5x with pitch kept", async () => {
    await key("Control", "r");
    await expect($("#speed-dialog")).toBeDisplayed();
    await axe("speed dialog");
    // Keep pitch defaults to on; make sure it is on whatever the clip had.
    if (!(await browser.execute(() => document.getElementById("speed-pitch").checked))) await $("#speed-pitch").click();
    await $("button=0.5×").click();
    await until(async () => {
      const sp = (await tl(agent)).main[0].speed;
      return sp.num === 1 && sp.den === 2 && sp.keep_pitch;
    }, "half speed, pitch kept");
    await expect($("#speed-dialog")).not.toBeDisplayed();
  });

  it("mixer: Alt+M opens it, the main fader and a track mute change the mix, meters answer", async () => {
    await key("Alt", "m");
    await expect($("#mixer")).toBeDisplayed();
    await setValue("#mix-main-gain", -12);
    await until(async () => (await tl(agent)).main_mix.gain_db === -12, "main fader -12 dB");
    const t2 = (await videoTracks())[1];
    await $(`#mix-${t2.id}-M`).click();
    await until(async () => (await videoTracks())[1].mix.mute === true, "track 2 muted");
    const m = await agent.call("mixer_meters");
    expect(Number.isFinite(m.master.momentary)).toBe(true);
    expect(Array.isArray(m.strips)).toBe(true);
    // Meter elements exist for main, both tracks and master.
    expect(await browser.execute(() => document.querySelectorAll("#mixer meter").length)).toBe(4);
    await axe("mixer");
  });
});
