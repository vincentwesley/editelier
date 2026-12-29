// Shared spec helpers. Plain execute() where possible: @wdio/tauri-service probes for its plugin
// before every $/click/find.
import { browser, expect } from "@wdio/globals";
import axeCore from "axe-core";

export const until = (fn, what, timeout = 20_000) => browser.waitUntil(fn, { timeout, interval: 100, timeoutMsg: `timed out: ${what}` });

/** The open project's timeline, from the agent's snapshot. */
export const tl = async (agent) => (await agent.call("snapshot")).project.timeline;

/** Keyboard shortcuts fire from the page, not from inputs: focus the timeline first. */
export async function key(...keys) {
  await browser.execute(() => document.getElementById("tl-scroll").focus());
  await browser.keys(keys);
}

// As a function, not a string: @wdio/tauri-service rewrites string scripts.
const loadAxe = new Function(axeCore.source);

/** No serious or critical axe violations on the current page. axe-core runs straight in the page:
 * its WebdriverIO wrapper still calls executeAsync, which WebdriverIO 10 removed. */
export async function axe(where) {
  await browser.execute(loadAxe);
  const bad = await browser.execute(async () => {
    const { violations } = await window.axe.run();
    return violations
      .filter((v) => v.impact === "serious" || v.impact === "critical")
      .map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`);
  });
  expect(bad.map((b) => `${where} ${b}`)).toEqual([]);
}

const isLight = () => browser.execute(() => document.documentElement.getAttribute("data-theme") === "light");

/** Switches to the light (`true`) or dark theme with the visible toggle, if not already there. */
export async function setTheme(light) {
  if ((await isLight()) === light) return;
  await browser.execute(() => [...document.querySelectorAll("[data-theme-toggle]")].find((b) => b.checkVisibility()).click());
  await until(async () => (await isLight()) === light, light ? "light theme" : "dark theme");
}

/** axe in dark, then light, then back to dark. */
export async function bothThemes(where) {
  await setTheme(false);
  await axe(`${where} dark`);
  await setTheme(true);
  await axe(`${where} light`);
  await setTheme(false);
}
