// A-UI-08 photo flow (D27) in the real app: import a still -> crop 4:5 -> look -> Save photo -> carousel of
// 3 slides. Drives the DOM with execute() (see walkthrough.spec.mjs for why). Files go to OUT (the export
// folder picker answers with it); screenshots of the crop editor and the carousel dialog go to qa-output/m4/.
import { mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { browser, expect } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { MEDIA, OUT } from "../wdio.conf.mjs";
import { key, tl, until } from "./helpers.mjs";

const QA = resolve(import.meta.dirname, "..", "..", "qa-output", "m4");
let agent;
const click = (sel) => browser.execute((s) => document.querySelector(s).click(), sel);
const shown = (sel) => browser.execute((s) => !!document.querySelector(s)?.checkVisibility(), sel);
const text = (sel) => browser.execute((s) => document.querySelector(s)?.textContent ?? "", sel);
const fill = (sel, v) =>
  browser.execute(
    (s, val) => {
      const e = document.querySelector(s);
      e.value = val;
      e.dispatchEvent(new Event("input", { bubbles: true }));
      e.dispatchEvent(new Event("change", { bubbles: true }));
    },
    sel,
    v,
  );
const shot = async (name) => {
  await browser.execute(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  await browser.saveScreenshot(join(QA, `${name}.png`));
};
/** Width and height from a PNG's IHDR. */
const pngSize = (file) => {
  const b = readFileSync(file);
  return [b.readUInt32BE(16), b.readUInt32BE(20)];
};
const outFiles = (re) => readdirSync(OUT).filter((f) => re.test(f)).sort();

describe("Photos (real app)", () => {
  before(async () => {
    rmSync(QA, { recursive: true, force: true });
    mkdirSync(QA, { recursive: true });
    mkdirSync(OUT, { recursive: true });
    for (const f of outFiles(/^pano/i)) rmSync(join(OUT, f), { force: true });
    agent = await connect();
  });
  after(() => agent?.close());

  it("A-UI-08: import a still -> crop 4:5 -> look -> save photo -> carousel of 3 slides", async () => {
    await browser.refresh();
    await until(() => shown("#welcome"), "welcome");
    await browser.execute(() => [...document.querySelectorAll("label.fmt")].find((x) => x.textContent.includes("YouTube video")).click());
    await click("#new-project button[type=submit]");
    await until(() => shown("#editor"), "editor");
    await browser.execute(() => {
      const n = document.getElementById("project-name");
      n.value = "pano";
      n.dispatchEvent(new Event("change"));
    });

    // Import like video: into the bin with a thumbnail, 5 s on the timeline.
    await agent.call("import_media", { paths: [join(MEDIA, "pano.png")] });
    const add = 'button[aria-label="Add pano.png to the timeline"]';
    await until(() => browser.execute((s) => !!document.querySelector(s), add), "pano.png in the bin", 60_000);
    await until(() => browser.execute(() => [...document.querySelectorAll("img.bin__thumb")].some((i) => i.complete && i.naturalWidth > 0)), "still thumbnail");
    await click(add);
    await until(async () => (await tl(agent)).main.length === 1, "still on the timeline");
    const c = (await tl(agent)).main[0];
    // 5 s, snapped to the last whole frame inside it (149 frames at the preset's 29.97 fps).
    expect(5 * 254_016_000_000 - c.duration).toBeGreaterThanOrEqual(0);
    expect(5 * 254_016_000_000 - c.duration).toBeLessThan(254_016_000_000 / 29.97);
    await agent.call("seek", { ticks: Math.round(c.duration / 2) });
    await browser.pause(200);
    await key("Alt", "ArrowDown"); // select the clip under the playhead
    await until(() => shown('#inspector input[name="crop-aspect"]'), "Crop & framing section");

    // Crop 4:5 with the preset, then open the on-picture editor (the native preview hides under it).
    await click('#inspector input[name="crop-aspect"][value="4:5"]');
    await until(async () => (await tl(agent)).main[0].framing.aspect === "4:5", "4:5 in the snapshot");
    const crop = (await tl(agent)).main[0].framing.crop;
    expect(crop[2] * 3240 / (crop[3] * 1350)).toBeCloseTo(0.8, 3);
    await click("#crop-edit");
    await until(() => browser.execute(() => (document.getElementById("crop-img")?.getAttribute("src") ?? "").startsWith("data:image/png")), "crop editor picture", 30_000);
    expect(await browser.execute(() => document.getElementById("preview").hidden)).toBe(true);
    await shot("crop-editor");
    await click("#crop-done");
    await until(() => browser.execute(() => !document.getElementById("preview").hidden), "preview back");

    // A look on the still, through the Looks panel; before/after still works.
    await click("#tab-looks");
    await until(() => browser.execute(() => document.querySelectorAll("#looks .look").length === 13), "13 look tiles", 60_000);
    await click('.look[data-look="golden-hour"]');
    await until(async () => (await tl(agent)).main[0].grade.look === "golden-hour", "look on the still");
    const graded = (await agent.call("frame_hash")).hash;
    await key("\\");
    await browser.pause(300);
    await click("#tab-inspector");

    // Save photo (PNG) from the export area: the selected still at its crop size, 1080x1350.
    await click('[data-action="export"]');
    await until(() => shown("#export-dialog"), "export dialog");
    await click("#export-pick");
    await until(async () => (await text("#export-folder")) === OUT, "export folder");
    await fill("#photo-format", "png");
    await click('#export-dialog [data-action="savePhoto"]');
    await until(() => outFiles(/^pano\.png$/i).length === 1, "saved photo", 60_000);
    expect(pngSize(join(OUT, "pano.png"))).toEqual([1080, 1350]);
    expect((await agent.call("frame_hash")).hash).toBe(graded);

    // Carousel: the wide selected photo defaults to a 3-slide seamless split; check it and save.
    await click('#export-dialog [data-action="carousel"]');
    await until(() => shown("#carousel-dialog"), "carousel dialog");
    await browser.execute(() => {
      const r = document.querySelector('input[name="carousel-mode"][value="panorama"]');
      r.checked = true;
      r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await fill("#carousel-count", "3");
    await until(() => browser.execute(() => document.querySelectorAll("#carousel-strip .slide:not(.slide--empty)").length === 3), "3 preview tiles");
    await shot("carousel-dialog");
    await click("#carousel-go");
    await until(async () => (await text("#carousel-status")).startsWith("Saved 3 slides"), "3 slides saved", 60_000);
    const slides = outFiles(/^pano-0[1-3]\.png$/i);
    expect(slides).toEqual(["pano-01.png", "pano-02.png", "pano-03.png"]);
    for (const f of slides) expect(pngSize(join(OUT, f))).toEqual([1080, 1350]);
  });
});
