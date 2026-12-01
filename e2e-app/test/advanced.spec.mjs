// Advanced colour (D28) in the real app: drag a wheel puck, add a curve point, every scope type,
// and a .editelier-look save/load round-trip (debug + agent builds answer the look dialogs with
// e2e.editelier-look in EDITELIER_TEST_EXPORT_DIR). Real pointer input via performActions.
import { existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { browser, expect } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { MEDIA, OUT } from "../wdio.conf.mjs";
import { tl, until } from "./helpers.mjs";

let agent;
const click = (sel) => browser.execute((s) => document.querySelector(s).click(), sel);
const shown = (sel) => browser.execute((s) => !!document.querySelector(s)?.checkVisibility(), sel);
const grade = async () => (await tl(agent)).main[0].grade;
const noErrors = async () => expect(await browser.execute(() => [...document.querySelectorAll(".hs-toast--danger")].map((t) => t.textContent))).toEqual([]);

/** Centre of `sel` in viewport pixels, after scrolling it into view. */
const centre = (sel) =>
  browser.execute((s) => {
    const el = document.querySelector(s);
    el.scrollIntoView({ block: "center" });
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2), w: r.width, h: r.height };
  }, sel);

/** A real left-button drag from (x, y) by (dx, dy) in a few steps. */
async function drag(x, y, dx, dy) {
  const steps = [1, 2, 3, 4].map((i) => ({ type: "pointerMove", duration: 30, x: Math.round(x + (dx * i) / 4), y: Math.round(y + (dy * i) / 4) }));
  await browser.performActions([
    { type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [{ type: "pointerMove", duration: 0, x, y }, { type: "pointerDown", button: 0 }, ...steps, { type: "pointerUp", button: 0 }] },
  ]);
  await browser.releaseActions();
}

describe("Advanced colour (real app)", () => {
  before(async () => {
    agent = await connect();
  });
  after(() => agent?.close());

  it("wheel puck, curve point, every scope and a look file round-trip", async () => {
    const look = join(OUT, "e2e.editelier-look");
    rmSync(look, { force: true });
    await browser.refresh();
    await until(() => shown("#welcome"), "welcome");
    await browser.execute(() => [...document.querySelectorAll("label.fmt")].find((x) => x.textContent.includes("YouTube video")).click());
    await click("#new-project button[type=submit]");
    await until(() => shown("#editor"), "editor");
    await agent.call("import_media", { paths: [join(MEDIA, "a.mp4")] });
    await until(() => browser.execute(() => !!document.querySelector('button[aria-label="Add a.mp4 to the timeline"]')), "a.mp4 in the bin", 60_000);
    await click('button[aria-label="Add a.mp4 to the timeline"]');
    await until(async () => (await tl(agent)).main.length === 1, "clip on the timeline");
    const neutral = (await agent.call("frame_hash")).hash;

    await click("#tab-looks");
    await until(() => shown("#looks-advanced"), "Advanced section");
    expect(await browser.execute(() => document.getElementById("looks-advanced").open)).toBe(false); // closed by default
    await browser.execute(() => document.querySelector("#looks-advanced summary").click());
    await until(() => shown(".wheel__disc"), "wheels shown");

    // Drag the Shadows (lift) puck up-right: lift gets a tint, as one undo step.
    const w = await centre(".wheel__disc");
    await drag(w.x, w.y, Math.round(w.w / 4), -Math.round(w.h / 4));
    await until(async () => (await grade()).wheels?.lift?.some((v) => Math.abs(v) > 1e-4), "lift tinted");
    const tinted = (await agent.call("frame_hash")).hash;
    expect(tinted).not.toBe(neutral);

    // Click the middle of the luma curve above the diagonal: one new point, brighter mids.
    const c = await centre(".curve__plot");
    await drag(c.x, c.y - Math.round(c.h / 8), 0, 0);
    await until(async () => ((await grade()).curves?.luma?.points?.length ?? 0) > 0, "luma curve point");
    const g = await grade();
    expect(g.curves.luma.points.some(([x, y]) => y > x)).toBe(true);
    expect((await agent.call("frame_hash")).hash).not.toBe(tinted);
    await noErrors();

    // Scopes: on, each type, off. The overlay draws over the viewer, never into the graded frame.
    const graded = (await agent.call("frame_hash")).hash;
    await click("#looks-scopes");
    await until(() => browser.execute(() => document.getElementById("looks-scopes").getAttribute("aria-pressed") === "true"), "scopes on");
    for (const kind of ["waveform", "parade", "histogram", "vectorscope"]) {
      await browser.execute((k) => {
        const s = document.getElementById("looks-scope-kind");
        s.value = k;
        s.dispatchEvent(new Event("change"));
      }, kind);
      await browser.pause(300);
      await noErrors();
      expect(await browser.execute(() => document.getElementById("looks-scope-kind").title)).not.toBe("");
    }
    expect((await agent.call("frame_hash")).hash).toBe(graded);
    await click("#looks-scopes");
    await until(() => browser.execute(() => document.getElementById("looks-scope-kind").hidden), "scopes off");

    // Save look, reset the grade, load it back: the wheels and curves return.
    await click("#looks-save-file");
    await until(() => existsSync(look), "look file written");
    const saved = await grade();
    await browser.execute(() => document.querySelectorAll(".curve__reset")[0].click());
    await browser.execute(() => document.querySelector(".wheel__disc").dispatchEvent(new MouseEvent("dblclick", { bubbles: true })));
    await until(async () => !(await grade()).curves?.luma?.points?.length && !(await grade()).wheels?.lift?.some((v) => Math.abs(v) > 1e-4), "grade reset");
    await click("#looks-load-file");
    await until(async () => ((await grade()).curves?.luma?.points?.length ?? 0) > 0, "look loaded");
    const loaded = await grade();
    expect(loaded.curves.luma).toEqual(saved.curves.luma);
    loaded.wheels.lift.forEach((v, i) => expect(Math.abs(v - saved.wheels.lift[i])).toBeLessThan(1e-6));
    expect((await agent.call("frame_hash")).hash).toBe(graded);
    await noErrors();
    rmSync(look, { force: true });
  });
});
