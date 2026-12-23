// Looks panel (D24) against the mock backend: apply, strength drag = one undo step, copy/paste, scope, axe, fit.
import { test, expect, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

test.skip(({ viewport }) => (viewport?.width ?? 0) < 1000, "the editor is a desktop app");
test.use({ viewport: { width: 1280, height: 720 } });

async function openLooks(page: Page, theme: "dark" | "light" = "dark", clips = ["Beach day 4K.mp4", "Interview.mp4"]) {
  await page.addInitScript((t) => localStorage.setItem("theme", t), theme);
  await page.goto("/");
  await page.getByRole("button", { name: "Start editing" }).click();
  await page.locator(".bin .panel-head").getByRole("button", { name: "Import" }).click();
  for (const c of clips) await page.getByRole("button", { name: `Add ${c} to the timeline` }).click();
  await expect(page.locator("#tl-clips li")).toHaveCount(clips.length);
  await page.getByRole("tab", { name: "Looks" }).click();
  const panel = page.getByRole("tabpanel", { name: "Looks" });
  await expect(panel.locator(".look")).toHaveCount(13);
  await expect(panel.locator("#looks-grid")).not.toHaveClass(/is-loading/);
  return panel;
}
const tile = (panel: ReturnType<Page["locator"]>, name: string) => panel.locator(".look", { hasText: name });

test("apply a look; thumbnails load; arrow keys move through the strip", async ({ page }) => {
  const panel = await openLooks(page);
  await expect(panel.locator("#looks-target")).toHaveText("Beach day 4K.mp4");
  await expect(tile(panel, "Golden Hour").locator("img")).toHaveAttribute("src", /^data:image\/svg/);
  await expect(tile(panel, "None")).toHaveAttribute("aria-pressed", "true");
  await expect(panel.getByLabel("Strength", { exact: true })).toBeDisabled();
  await tile(panel, "Golden Hour").click();
  await expect(tile(panel, "Golden Hour")).toHaveAttribute("aria-pressed", "true");
  await expect(tile(panel, "None")).toHaveAttribute("aria-pressed", "false");
  await expect(panel.locator("#looks-blurb")).toContainText("Warm sunset glow");
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", "Undo Grade");
  // Keyboard: arrows move focus, Enter applies.
  await page.keyboard.press("ArrowRight");
  await expect(tile(panel, "Teal & Ember")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(tile(panel, "Neon Night")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(tile(panel, "Neon Night")).toHaveAttribute("aria-pressed", "true");
});

test("strength drag is live and one undo step; detent at 100 %; double-click resets", async ({ page }) => {
  const panel = await openLooks(page);
  await tile(panel, "Neon Night").click();
  const slider = panel.getByLabel("Strength", { exact: true });
  await expect(slider).toBeEnabled();
  await expect(panel.locator("#looks-strength-out")).toHaveText("100 %");
  await slider.scrollIntoViewIfNeeded();
  const box = (await slider.boundingBox())!;
  const y = box.y + box.height / 2;
  await page.mouse.move(box.x + box.width * (100 / 150), y);
  await page.mouse.down();
  for (let i = 1; i <= 8; i++) await page.mouse.move(box.x + box.width * ((100 + i * 5) / 150), y);
  await page.mouse.move(box.x + box.width - 1, y);
  await page.mouse.up();
  await expect(panel.locator("#looks-strength-out")).toHaveText(/^1[45]\d %$/);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(panel.locator("#looks-strength-out")).toHaveText("100 %");
  await expect(tile(panel, "Neon Night")).toHaveAttribute("aria-pressed", "true"); // the look itself is a separate step
  await slider.fill("98");
  await expect(panel.locator("#looks-strength-out")).toHaveText("100 %");
  await slider.fill("40");
  await expect(panel.locator("#looks-strength-out")).toHaveText("40 %");
  await slider.dblclick({ position: { x: 2, y: 4 } });
  await expect(panel.locator("#looks-strength-out")).toHaveText("100 %");
});

test("Light & colour sliders, skin protect, copy / paste with parts", async ({ page }) => {
  const panel = await openLooks(page);
  await tile(panel, "Faded Memory").click();
  await panel.locator("summary", { hasText: "Light & colour" }).click();
  await panel.getByRole("slider", { name: "Light" }).fill("1");
  await expect(panel.locator("#looks-exposure-out")).toHaveText("+1.00 EV");
  await panel.getByLabel("Warmth").fill("30");
  await expect(panel.locator("#looks-temp-out")).toHaveText("+30");
  const skin = panel.getByRole("button", { name: "Skin protect" });
  await expect(skin).toHaveAttribute("aria-pressed", "true");
  await skin.click();
  await expect(skin).toHaveAttribute("aria-pressed", "false");
  await page.keyboard.press("Control+Alt+C");
  await expect(page.locator(".toast")).toContainText("Grade copied");

  // Second clip: move the playhead onto it (no selection = the clip under the playhead).
  await page.locator("#tl-scroll").focus();
  await page.keyboard.press("ArrowDown");
  await expect(panel.locator("#looks-target")).toHaveText("Interview.mp4");
  await expect(tile(panel, "None")).toHaveAttribute("aria-pressed", "true");
  await panel.getByRole("combobox", { name: "Paste" }).selectOption("look");
  await page.keyboard.press("Control+Alt+V");
  await expect(tile(panel, "Faded Memory")).toHaveAttribute("aria-pressed", "true");
  await expect(skin).toHaveAttribute("aria-pressed", "false");
  await expect(panel.locator("#looks-exposure-out")).toHaveText("0.00 EV"); // look only: fix untouched
  await panel.getByRole("combobox", { name: "Paste" }).selectOption("all");
  await panel.getByRole("button", { name: "Paste grade" }).click();
  await expect(panel.locator("#looks-exposure-out")).toHaveText("+1.00 EV");
  await panel.getByRole("slider", { name: "Light" }).dblclick();
  await expect(panel.locator("#looks-exposure-out")).toHaveText("0.00 EV");
  // The ? sheet lists the new keys.
  await page.locator("#tl-scroll").focus();
  await page.keyboard.press("Shift+Slash");
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(sheet.locator("tbody")).toContainText("Ctrl+Alt+C");
  await expect(sheet.locator("tbody")).toContainText("Ctrl+Alt+V");
  await expect(sheet.locator("tbody")).toContainText("Hold to see the original");
});

test("scope: selected clips, whole project, apply to all", async ({ page }) => {
  const panel = await openLooks(page, "dark", ["Beach day 4K.mp4", "Interview.mp4", "Phone clip VFR.mp4"]);
  const canvas = page.locator("#tl-canvas");
  await page.locator("#tl-scroll").focus();
  await page.keyboard.press("Shift+Z"); // fit: the whole timeline is in view
  const w = (await canvas.boundingBox())!.width;
  await canvas.click({ position: { x: 8, y: 90 } });
  await canvas.click({ position: { x: w - 50, y: 90 }, modifiers: ["Control"] });
  const sel = panel.getByRole("radio", { name: "Selected (2)" });
  await expect(sel).toBeEnabled();
  await sel.check({ force: true });
  await expect(panel.locator("#looks-target")).toHaveText("2 clips");
  await tile(panel, "Silver").click();
  // Project look on the unselected middle clip.
  await panel.getByRole("radio", { name: "Whole project" }).check({ force: true });
  await expect(panel.locator("#looks-target")).toHaveText("Whole project");
  await expect(panel.locator("#looks-all")).toBeDisabled();
  await tile(panel, "Clean Pop").click();
  await expect(tile(panel, "Clean Pop")).toHaveAttribute("aria-pressed", "true");
  await panel.getByRole("radio", { name: "This clip" }).check({ force: true });
  await expect(tile(panel, "Silver")).toHaveAttribute("aria-pressed", "true"); // clip 1 keeps its own look
  // Deselect (click an empty title lane), then put the playhead on the middle clip.
  await canvas.click({ position: { x: w - 45, y: 45 } });
  await page.keyboard.press("Home");
  await page.keyboard.press("ArrowDown");
  await expect(panel.locator("#looks-target")).toHaveText("Interview.mp4");
  await expect(panel.locator("#looks-follow")).toHaveText("Following the project look: Clean Pop.");
  await panel.getByRole("button", { name: "Apply to all" }).click();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", "Undo Apply grade to all");
});

test("before/after: hold \\ shows the original, split view shows the divider", async ({ page }) => {
  const panel = await openLooks(page);
  await tile(panel, "Golden Hour").click();
  await page.locator("#tl-scroll").focus();
  await expect(page.locator("#compare")).toBeHidden();
  await page.keyboard.down("Backslash");
  await expect(page.locator("#compare-flag")).toBeVisible();
  await page.keyboard.up("Backslash");
  await expect(page.locator("#compare")).toBeHidden();
  await panel.getByRole("button", { name: "Split view" }).click();
  const x = page.getByRole("slider", { name: "Before and after divider" });
  await expect(x).toBeVisible();
  const pw = (await page.locator("#preview").boundingBox())!.width;
  expect(Math.abs((await x.boundingBox())!.width - pw)).toBeLessThan(2);
  await x.fill("250");
  await panel.getByRole("button", { name: "Split view" }).click();
  await expect(page.locator("#compare")).toBeHidden();
});

test("Natural runs auto fix once; Auto fills Light & colour; show protected area follows skin protect", async ({ page }) => {
  const panel = await openLooks(page);
  await expect(tile(panel, "None").locator("img")).toHaveAttribute("src", /^data:image\/svg/);
  await panel.locator("summary", { hasText: "Light & colour" }).click();
  await tile(panel, "Natural").click();
  await expect(tile(panel, "Natural")).toHaveAttribute("aria-pressed", "true");
  const light = panel.locator("#looks-exposure-out");
  const fixed = await light.textContent();
  expect(await panel.locator("#looks-temp-out").textContent()).not.toBe("0");
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", "Undo Grade");
  // Editable, and re-applying Natural keeps the user's fix.
  await panel.getByRole("slider", { name: "Light" }).fill("1");
  await tile(panel, "Silver").click();
  await tile(panel, "Natural").click();
  await expect(light).toHaveText("+1.00 EV");
  await panel.getByRole("button", { name: "Auto" }).click();
  await expect(light).toHaveText(fixed!);

  const skin = panel.getByRole("button", { name: "Skin protect" });
  const view = panel.getByRole("button", { name: "Show protected area" });
  await view.click();
  await expect(view).toHaveAttribute("aria-pressed", "true");
  await skin.click();
  await expect(view).toBeDisabled();
  await expect(view).toHaveAttribute("aria-pressed", "false");
  await skin.click();
  await expect(skin).toHaveAttribute("aria-pressed", "true");
  await expect(view).toBeEnabled();
});

test("Inspector: Source is Apple Log is an undoable media setting", async ({ page }) => {
  await openLooks(page);
  await page.getByRole("tab", { name: "Inspector" }).click();
  await page.locator("#tl-canvas").click({ position: { x: 8, y: 90 } });
  const log = page.getByRole("checkbox", { name: "Source is Apple Log" });
  await expect(log).not.toBeChecked();
  await log.check();
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", "Undo Source is Apple Log");
  await expect(log).toBeChecked();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(page.getByRole("checkbox", { name: "Source is Apple Log" })).not.toBeChecked();
});

for (const theme of ["dark", "light"] as const) {
  test(`axe + 1280x720 fit with the Looks panel (${theme})`, async ({ page }) => {
    const panel = await openLooks(page, theme);
    await tile(panel, "Blue Hour Room").click();
    await panel.locator("summary", { hasText: "Light & colour" }).click();
    await panel.getByRole("button", { name: "Split view" }).click();
    await page.waitForTimeout(400);
    const bad = (await new AxeBuilder({ page }).analyze()).violations
      .filter((v) => ["serious", "critical"].includes(v.impact ?? ""))
      .map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`);
    expect(bad).toEqual([]);
    const over = await page.evaluate(() => {
      const out: string[] = [];
      const de = document.documentElement;
      if (de.scrollWidth > innerWidth || de.scrollHeight > innerHeight) out.push(`page ${de.scrollWidth}x${de.scrollHeight}`);
      const looks = document.getElementById("looks")!;
      if (looks.scrollWidth > looks.clientWidth) out.push("looks scrolls sideways");
      for (const el of document.querySelectorAll<HTMLElement>(".bar, .bin, .viewer, .inspector, .timeline, #preview, #compare")) {
        const r = el.getBoundingClientRect();
        if (r.right > innerWidth + 0.5 || r.bottom > innerHeight + 0.5) out.push(el.className || el.id);
      }
      return out;
    });
    expect(over).toEqual([]);
    expect((await page.locator("#preview").boundingBox())!.width).toBeGreaterThan(400);
    await page.locator("#looks").evaluate((e) => (e.scrollTop = 0));
    await page.screenshot({ path: `../qa-output/looks-${theme}.png` });
  });
}

test("reduced motion: the Looks panel runs no animations", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const panel = await openLooks(page);
  await tile(panel, "Silver").hover();
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0);
});
