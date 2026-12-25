// Landing-page screenshots (site/public/shots/): the real debug app, off-screen, grading real CC BY clips.
// Not part of `npm test`. Run: SHOTS_CLIPS="a.mp4;b.mp4" SHOTS_OUT=<dir> npx wdio run wdio.conf.mjs --spec shots/site-shots.spec.mjs
// Each clip gets every look as a full-window PNG (`<clip>-<look>.png`) plus a split view; `rects.json` holds the
// preview and split-view rectangles in window pixels for cropping (site/README.md has the clip and WebP steps).
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { crc32, deflateSync } from "node:zlib";
import { browser } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { tl, until } from "../test/helpers.mjs";

const CLIPS = (process.env.SHOTS_CLIPS ?? "").split(";").filter(Boolean);
const OUT_DIR = process.env.SHOTS_OUT;
let agent;

const click = (sel) => browser.execute((s) => document.querySelector(s).click(), sel);
const shown = (sel) => browser.execute((s) => !!document.querySelector(s)?.checkVisibility(), sel);

/** The agent's 32-bit top-down BMP as a PNG (same as walkthrough.spec.mjs). */
function png(bmp, w, h) {
  const row = w * 4 + 1;
  const raw = Buffer.alloc(row * h);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const s = 54 + (y * w + x) * 4;
      const d = y * row + 1 + x * 4;
      raw[d] = bmp[s + 2];
      raw[d + 1] = bmp[s + 1];
      raw[d + 2] = bmp[s];
      raw[d + 3] = 255;
    }
  const chunk = (type, data) => {
    const td = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(8 + td.length);
    out.writeUInt32BE(data.length, 0);
    td.copy(out, 4);
    out.writeUInt32BE(crc32(td), 4 + td.length);
    return out;
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

async function shot(name) {
  await browser.execute(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  await browser.pause(700); // the native preview renders the new grade
  const bmp = join(tmpdir(), `editelier-shot-${name}.bmp`);
  rmSync(bmp, { force: true });
  const s = await agent.call("screenshot", { path: bmp });
  writeFileSync(join(OUT_DIR, `${name}.png`), png(readFileSync(bmp), s.width, s.height));
  rmSync(bmp, { force: true });
  return s;
}

const thumbsReady = () =>
  until(() => browser.execute(() => !document.querySelector("#looks-grid.is-loading") && (document.querySelector(".look img")?.src ?? "").startsWith("data:image/png")), "look thumbnails", 60_000);

describe("Site screenshots", () => {
  before(async () => {
    if (!CLIPS.length || !OUT_DIR) throw new Error("set SHOTS_CLIPS and SHOTS_OUT");
    mkdirSync(OUT_DIR, { recursive: true });
    agent = await connect();
  });
  after(() => agent?.close());

  it("captures every look on every clip, plus a split view", async () => {
    await until(() => shown("#welcome"), "welcome");
    await browser.execute(() => [...document.querySelectorAll("label.fmt")].find((x) => x.textContent.includes("YouTube video")).click());
    await click("#new-project button[type=submit]");
    await until(() => shown("#editor"), "editor");
    await agent.call("import_media", { paths: CLIPS });
    const names = CLIPS.map((p) => basename(p));
    for (const n of names) {
      const sel = `button[aria-label="Add ${n} to the timeline"]`;
      await until(() => browser.execute((s) => !!document.querySelector(s), sel), `${n} in the bin`, 120_000);
      await click(sel);
    }
    await until(async () => (await tl(agent)).main.length === names.length, "clips on the timeline");
    // Proxies and first decode settle before the captures.
    await browser.pause(5000);
    // Media thumbnails load through the asset protocol (scope: the cache folder, main.rs).
    await until(
      () => browser.execute(() => [...document.querySelectorAll("img.bin__thumb")].every((i) => i.complete && i.naturalWidth > 0)),
      "bin thumbnails loaded",
    );
    await click("#tab-looks");
    const looks = await browser.execute(() => [...document.querySelectorAll("#looks .look")].map((b) => b.dataset.look));
    // Element boxes in screenshot pixels: PrintWindow includes the window frame and title bar.
    const box = async (s, ids) => {
      const [r, w, h, k] = await browser.execute((ids) => {
        const a = document.getElementById(ids[0]).getBoundingClientRect();
        const b = document.getElementById(ids.at(-1)).getBoundingClientRect();
        return [[a.x, a.y, a.width, b.bottom - a.y], innerWidth, innerHeight, devicePixelRatio];
      }, ids);
      const ox = (s.width - w * k) / 2;
      const oy = s.height - h * k - ox;
      return { client: [ox, oy, w * k, h * k].map(Math.round), box: [r[0] * k + ox, r[1] * k + oy, r[2] * k, r[3] * k].map(Math.round) };
    };
    const rects = {};
    let start = 0;
    for (const [i, c] of (await tl(agent)).main.entries()) {
      const stem = names[i].replace(/\.[^.]+$/, "");
      const len = c.source_out - c.source_in;
      await agent.call("seek", { ticks: Math.round(start + len / 2) });
      start += len;
      await until(() => browser.execute((n) => document.getElementById("looks-target").textContent === n, names[i]), `${names[i]} targeted`);
      for (const look of looks) {
        await click(`.look[data-look="${look}"]`);
        await until(() => browser.execute((l) => document.querySelector(`.look[data-look="${l}"]`).getAttribute("aria-pressed") === "true", look), `${look} active`);
        await thumbsReady();
        const s = await shot(`${stem}-${look || "none"}`);
        ({ client: rects.client, box: rects.preview } = await box(s, ["preview"]));
      }
      // Split view with Teal & Ember (reads well against the original).
      await click('.look[data-look="teal-and-ember"]');
      await click("#looks-split");
      await until(() => shown("#compare-split"), "split chrome");
      rects.split = (await box(await shot(`${stem}-split`), ["viewer-stage", "compare"])).box;
      await click("#looks-split");
      await until(async () => !(await shown("#compare-split")), "split off");
    }
    // Hero: the first clip with Golden Hour, after the autosave has settled (no "Saving…").
    await agent.call("seek", { ticks: Math.round(((await tl(agent)).main[0].source_out - (await tl(agent)).main[0].source_in) / 2) });
    await until(() => browser.execute((n) => document.getElementById("looks-target").textContent === n, names[0]), "first clip targeted");
    await click('.look[data-look="golden-hour"]');
    await until(() => browser.execute(() => document.querySelector('.look[data-look="golden-hour"]').getAttribute("aria-pressed") === "true"), "Golden Hour active");
    await until(async () => (await tl(agent)).main[0].grade.look === "golden-hour", "grade in the snapshot");
    await thumbsReady();
    await until(() => browser.execute(() => document.getElementById("save-state").textContent.startsWith("Saved")), "autosave settled", 30_000);
    await shot("hero");
    writeFileSync(join(OUT_DIR, "rects.json"), JSON.stringify(rects));
  });
});
