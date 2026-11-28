// Looks panel (D24) in the real app: apply a look through the UI, the graded frame differs from neutral,
// and holding \ shows the original. Drives the DOM with execute() (see walkthrough.spec.mjs for why).
import { join } from "node:path";
import { browser, expect } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { MEDIA } from "../wdio.conf.mjs";

let agent;
const tl = async () => (await agent.call("snapshot")).project.timeline;
const hash = async () => (await agent.call("frame_hash")).hash;
const until = (fn, what, timeout = 20_000) => browser.waitUntil(fn, { timeout, interval: 100, timeoutMsg: `timed out: ${what}` });
const click = (sel) => browser.execute((s) => document.querySelector(s).click(), sel);
const shown = (sel) => browser.execute((s) => !!document.querySelector(s)?.checkVisibility(), sel);
const key = (type, value) => browser.performActions([{ type: "key", id: "kb", actions: [{ type, value }] }]);

describe("Looks panel (real app)", () => {
  before(async () => {
    agent = await connect();
  });
  after(() => agent?.close());

  it("applies a look via the UI; the frame changes; holding \\ shows the original", async () => {
    await browser.refresh();
    await until(() => shown("#welcome"), "welcome");
    await browser.execute(() => [...document.querySelectorAll("label.fmt")].find((x) => x.textContent.includes("YouTube video")).click());
    await click("#new-project button[type=submit]");
    await until(() => shown("#editor"), "editor");
    await agent.call("import_media", { paths: [join(MEDIA, "a.mp4")] });
    await until(() => browser.execute(() => !!document.querySelector('button[aria-label="Add a.mp4 to the timeline"]')), "a.mp4 in the bin", 60_000);
    await click('button[aria-label="Add a.mp4 to the timeline"]');
    await until(async () => (await tl()).main.length === 1, "clip on the timeline");
    const c = (await tl()).main[0];
    await agent.call("seek", { ticks: Math.round((c.source_out - c.source_in) / 2) });
    await browser.pause(200);
    const neutral = await hash();

    await click("#tab-looks");
    await until(() => browser.execute(() => document.querySelectorAll("#looks .look").length === 13), "13 look tiles");
    // Live thumbnails: real 192x108 PNG renders of the current frame.
    await until(
      () => browser.execute(() => !document.querySelector("#looks-grid.is-loading") && (document.querySelector('.look[data-look="golden-hour"] img')?.src ?? "").startsWith("data:image/png")),
      "look thumbnails",
      60_000,
    );
    await click('.look[data-look="golden-hour"]');
    await until(async () => (await tl()).main[0].grade.look === "golden-hour", "grade in the snapshot");
    await until(() => browser.execute(() => document.querySelector('.look[data-look="golden-hour"]').getAttribute("aria-pressed") === "true"), "active look marked");
    const graded = await hash();
    expect(graded).not.toBe(neutral);

    // Hold \ (a real key down/up): the viewer shows the ungraded frame, then the grade again.
    await browser.execute(() => document.getElementById("tl-scroll").focus());
    await key("keyDown", "\\");
    await until(() => shown("#compare-flag"), "Before flag");
    const held = await hash();
    expect(held).not.toBe(graded);
    expect(held).toBe(neutral); // a neutral grade is identity on SDR (A-COL-01)
    await key("keyUp", "\\");
    await until(async () => !(await shown("#compare")), "Before flag gone");
    expect(await hash()).toBe(graded);
  });
});
