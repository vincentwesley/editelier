// House checks on every page: axe in both themes at phone and desktop width, same-origin only, no overflow, reduced motion.
// Preview servers ignore _headers: tests/headers.test.ts checks that file.
import { test, expect } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

const PATHS = ["/", "/privacy", "/credits", "/404.html"];
const WIDTHS = [375, 1280];

for (const path of PATHS) {
  for (const theme of ["dark", "light"] as const) {
    for (const width of WIDTHS) {
      test(`${path}: axe, same-origin only, no overflow (${theme}, ${width}px)`, async ({ page, baseURL }) => {
        const off: string[] = [];
        page.on("request", (r) => {
          if (r.url().startsWith("http") && !r.url().startsWith(baseURL!)) off.push(r.url());
        });
        await page.setViewportSize({ width, height: 900 });
        await page.addInitScript((t) => localStorage.setItem("theme", t), theme);
        await page.goto(path);
        await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
        await page.waitForTimeout(1000); // let the hero entrance settle before axe
        const bad = (await new AxeBuilder({ page }).analyze()).violations.filter((v) =>
          ["serious", "critical"].includes(v.impact ?? ""),
        );
        expect(bad.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`)).toEqual([]);
        expect(off).toEqual([]);
      });
    }
  }

  test(`${path}: reduced motion runs no animations`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto(path);
    await page.mouse.wheel(0, 2000);
    await page.locator("a:not(.hs-skip), button").first().hover();
    expect(await page.evaluate(() => document.getAnimations().length)).toBe(0);
  });
}

test("dark by default even when the OS prefers light", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("every Download link points to the latest GitHub release", async ({ page }) => {
  await page.goto("/");
  const links = page.locator("a[data-download], a:text-is('Download'), a:has-text('Download for Windows')");
  expect(await links.count()).toBeGreaterThan(0);
  for (const href of await links.evaluateAll((as) => as.map((a) => a.getAttribute("href")))) {
    expect(href).toBe("https://github.com/vincentwesley/editelier/releases/latest");
  }
  await page.goto("/privacy");
  await expect(page.locator(".top a:text-is('Download')")).toHaveAttribute("href", "https://github.com/vincentwesley/editelier/releases/latest");
});

test("the looks picker swaps the look and the range moves the split", async ({ page }) => {
  await page.goto("/");
  const after = page.locator("[data-after]");
  await page.locator('.look[data-look="silver"]').click();
  await expect(page.locator('.look[data-look="silver"]')).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator('.look[aria-pressed="true"]')).toHaveCount(1);
  await expect(after).toHaveAttribute("src", "/shots/look-silver.webp");
  await expect(page.locator("[data-line-out]")).toHaveText("Silver: Punchy black and white.");
  await page.locator("[data-split]").fill("20");
  await expect(page.locator(".compare")).toHaveAttribute("style", /--split: 20%/);
  // Every screenshot the page references exists.
  for (const src of await page.locator("img").evaluateAll((is) => is.map((i) => (i as HTMLImageElement).currentSrc || (i as HTMLImageElement).src))) {
    expect((await page.request.get(src)).status(), src).toBe(200);
  }
});

test("no other editors' trademarks in the copy (D19)", async ({ page }) => {
  for (const path of PATHS) {
    await page.goto(path);
    expect(await page.locator("body").innerText()).not.toMatch(/premiere|davinci|resolve|capcut/i);
  }
});
