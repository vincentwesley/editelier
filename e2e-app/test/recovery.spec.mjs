// A-UI-07 (D26): kill the app mid-edit (TerminateProcess by PID), relaunch, and the project comes
// back from the crash journal with a one-line banner. KILLS random points (milestone: 10).
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { browser, $, expect } from "@wdio/globals";
import { connect } from "../agent.mjs";
import { DATA as DATA_ROOT, MEDIA } from "../wdio.conf.mjs";
import { until } from "./helpers.mjs";

const KILLS = Number(process.env.EDITELIER_E2E_KILLS ?? 3);
const DATA = join(DATA_ROOT, "data");

/** PID in the newest live journal lock: the app this session drives. */
function appPid() {
  const live = new Set(
    spawnSync("tasklist", ["/FO", "CSV", "/NH", "/FI", "IMAGENAME eq editelier.exe"], { encoding: "utf8" })
      .stdout.split("\n")
      .map((l) => Number(l.split('","')[1]))
      .filter(Boolean),
  );
  const locks = ["journal", "autosave"]
    .map((k) => join(DATA, k))
    .filter(existsSync)
    .flatMap((d) => readdirSync(d).map((n) => join(d, n, "lock")))
    .filter(existsSync)
    .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
  return locks.map((l) => Number(readFileSync(l, "utf8"))).find((p) => live.has(p));
}

/** What recovery must reproduce: name and main track (history only back to the last autosave). */
async function state(agent) {
  const s = await agent.call("snapshot");
  return { name: s.project.name, main: s.project.timeline.main.map((c) => [c.media_id, c.source_in, c.source_out]) };
}

describe("A-UI-07 crash recovery", () => {
  let agent;
  let seed = 7;
  const rnd = (n) => ((seed = (seed * 48271) % 2147483647), seed % n);

  it("A-UI-07: starts a project with media", async () => {
    agent = await connect();
    await $("#new-project button[type=submit]").click();
    await expect($("#editor")).toBeDisplayed();
    await agent.call("import_media", { paths: ["a.mp4", "b.mp4"].map((f) => join(MEDIA, f)) });
    await until(async () => (await agent.call("snapshot")).project.media.length === 2, "2 media");
  });

  for (let k = 0; k < KILLS; k++)
    it(`A-UI-07 kill ${k + 1}/${KILLS}: reopens with the banner and the same timeline`, async () => {
      const media = (await agent.call("snapshot")).project.media.map((m) => m.id);
      for (let i = 0, n = 2 + rnd(6); i < n; i++) {
        const op = rnd(4);
        if (op === 0 && (await agent.call("snapshot")).undo_label) await agent.call("run_command", { name: "history.undo", args: {} });
        else if (op === 1) await agent.call("run_command", { name: "project.rename", args: { name: `Crash ${k}.${i}` } });
        else await agent.call("run_command", { name: "timeline.append", args: { media_id: media[rnd(2)] } });
      }
      const want = await state(agent);
      await browser.pause(1200); // the journal syncs within 0.5 s; 1 s is the budget
      const pid = appPid();
      expect(pid).toBeGreaterThan(0);
      agent.close();
      spawnSync("taskkill", ["/PID", String(pid), "/F"]);
      await browser.reloadSession().catch(() => {}); // the old session's app is gone
      agent = await connect();
      const banner = $(".toast--recovered");
      await banner.waitForDisplayed({ timeout: 60_000 });
      expect(await banner.getText()).toMatch(/^Recovered your unsaved changes from .+\.$/m);
      await expect($("#editor")).toBeDisplayed();
      expect(await state(agent)).toEqual(want);
      // One banner, closable (44px X).
      const close = await banner.$(".toast__close");
      expect((await close.getSize()).width).toBeGreaterThanOrEqual(44);
      await close.click();
      await expect($(".toast--recovered")).not.toBeExisting();
    });

  after(() => agent?.close());
});
