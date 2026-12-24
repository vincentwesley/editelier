// Editor flows against `vite preview` with the in-memory mock backend (no Tauri). Desktop sizes only.
import { test, expect, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

test.skip(({ viewport }) => (viewport?.width ?? 0) < 1000, "the editor is a desktop app");
test.use({ viewport: { width: 1280, height: 720 } });

const clips = (page: Page) => page.locator("#tl-clips li");

async function start(page: Page, theme: "dark" | "light" = "dark") {
  await page.addInitScript((t) => localStorage.setItem("theme", t), theme);
  await page.goto("/");
  await page.getByRole("button", { name: "Start editing" }).click();
  await expect(page.locator("#editor")).toBeVisible();
}

async function importAndAppend(page: Page) {
  await page.locator(".bin .panel-head").getByRole("button", { name: "Import" }).click();
  await expect(page.locator("#bin-list > li")).toHaveCount(4);
  await page.getByRole("button", { name: "Add Beach day 4K.mp4 to the timeline" }).click();
  await expect(clips(page)).toHaveCount(1);
}

/** Puts the song on the Music track and selects it (the lowest clip under the playhead). */
async function addMusic(page: Page) {
  await page.getByRole("button", { name: "Add Theme song.mp3 to the timeline" }).click();
  await clips(page).filter({ hasText: "Music: Theme song.mp3" }).waitFor();
  await page.keyboard.press("Alt+ArrowUp");
  await expect(page.locator("#in-gain")).toBeVisible();
}

test("welcome → editor: format sets the canvas, coming-from sets the keymap", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "What are you making?" })).toBeVisible();
  await page.getByText("Short, Reel or TikTok").click();
  await page.getByText("Premiere Pro").click();
  await page.locator("#project-name-new").fill("My short");
  await page.getByRole("button", { name: "Start editing" }).click();
  await expect(page.locator("#welcome")).toBeHidden();
  await expect(page.getByRole("textbox", { name: "Project name" })).toHaveValue("My short");
  await expect(page.locator("#preview")).toHaveAttribute("data-aspect", "9:16");
  await expect(page.locator("#bin-empty")).toContainText("Drop clips, music or photos here");
  await page.keyboard.press("Shift+Slash");
  const sheet = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(sheet).toBeVisible();
  await sheet.getByRole("searchbox").fill("split");
  await expect(sheet.locator("tbody tr")).toHaveCount(1);
  await expect(sheet.locator("tbody")).toContainText("Ctrl+K");
  await page.keyboard.press("Escape"); // first Esc clears the search box (native), the second closes
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();
});

test("import → append → split → undo, plus drag from the bin", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await expect(page.locator("#bin-list")).toContainText("4K");
  await expect(page.locator("#bin-list")).toContainText("VFR");
  await expect(page.locator("#bin-list")).toContainText("Proxy");

  for (let i = 0; i < 45; i++) await page.keyboard.press("ArrowRight");
  await expect(page.locator("#timecode")).toHaveText("00:00:01;15");
  await page.keyboard.press("s");
  await expect(clips(page)).toHaveCount(2);
  await expect(page.getByRole("button", { name: "Undo" })).toHaveAttribute("title", "Undo Split clip");
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(clips(page)).toHaveCount(1);
  await page.keyboard.press("Control+Shift+Z");
  await expect(clips(page)).toHaveCount(2);

  await page.locator('[data-media]', { hasText: "Interview.mp4" }).dragTo(page.locator("#tl-scroll"), { targetPosition: { x: 5, y: 100 } });
  await expect(clips(page)).toHaveCount(3);
  await expect(clips(page).first()).toContainText("Interview.mp4");
});

test("titles and music show in the inspector", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await page.getByRole("button", { name: "Add title", exact: true }).click();
  await expect(page.getByLabel("Text")).toHaveValue("Your title");
  await page.getByLabel("Text").fill("Hello there");
  await page.getByLabel("Font").selectOption("Inter");
  await expect(clips(page).filter({ hasText: "Title: Hello there" })).toHaveCount(1);
  await page.getByRole("button", { name: "Add Theme song.mp3 to the timeline" }).click();
  await expect(clips(page).filter({ hasText: "Music: Theme song.mp3" })).toHaveCount(1);
});

test("a slider works while you drag it, and the whole drag is one undo step", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await addMusic(page);
  const undo = page.locator("#undo");
  await expect(undo).toHaveAttribute("title", "Undo Add music");
  const box = (await page.locator("#in-gain").boundingBox())!;
  const at = (k: number) => page.mouse.move(box.x + box.width * k, box.y + box.height / 2);
  const slider = await page.locator("#in-gain").elementHandle();
  await at(0.6);
  await page.mouse.down();
  for (const k of [0.5, 0.4, 0.3, 0.2]) await at(k);
  // Still held: the project already has the new volume, and the slider is the same element.
  await expect(undo).toHaveAttribute("title", "Undo Music volume and fades");
  expect(await slider!.evaluate((el) => el.isConnected)).toBe(true);
  await page.mouse.up();
  await expect(page.locator("#in-gain-out")).toHaveText(/^-2\d\.\d dB$/);
  await undo.click();
  await expect(undo).toHaveAttribute("title", "Undo Add music");
  await expect(page.locator("#in-gain-out")).toHaveText("0.0 dB");

  // Back to where it began: no `change` event, but the panel must come back to life.
  await page.getByRole("tab", { name: "Mixer" }).click();
  await page.locator("#mix-master-gain").scrollIntoViewIfNeeded();
  const m = (await page.locator("#mix-master-gain").boundingBox())!;
  const x0 = m.x + m.width * (60 / 72); // 0 dB, where the thumb rests
  await page.mouse.move(x0, m.y + m.height / 2);
  await page.mouse.down();
  await page.mouse.move(x0 - 40, m.y + m.height / 2, { steps: 3 });
  await expect(undo).toHaveAttribute("title", "Undo Master volume");
  await page.mouse.move(x0, m.y + m.height / 2);
  await page.mouse.up();
  await page.locator('[id^="mix-"][id$="-M"]').last().click();
  await expect(page.locator('[id^="mix-"][id$="-M"]').last()).toHaveAttribute("aria-pressed", "true");
});

test("dragging a fade past the other one and back leaves the other one alone", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await addMusic(page);
  const fout = page.locator("#in-fout");
  await fout.fill("5");
  await expect(page.locator("#undo")).toHaveAttribute("title", "Undo Music volume and fades"); // the panel has rebuilt
  await expect(page.locator("#in-fout-out")).toHaveText("5.0 s");
  const box = (await page.locator("#in-fin").boundingBox())!;
  await page.mouse.move(box.x + 8, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width - 2, box.y + box.height / 2, { steps: 5 });
  await page.waitForTimeout(100);
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height / 2, { steps: 5 });
  await page.mouse.up();
  await expect(page.locator("#in-fin-out")).not.toHaveText("0.0 s");
  await expect(page.locator("#in-fout-out")).toHaveText("5.0 s");
});

test("a locked track belongs to the project: it can be undone, and its clips stay put", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await addMusic(page);
  const music = clips(page).filter({ hasText: "Music: Theme song.mp3" });
  await expect(music).toHaveCount(1);
  const lock = page.getByRole("button", { name: "Lock Music" });
  await lock.click();
  await expect(lock).toHaveAttribute("aria-pressed", "true");
  await expect(lock).toBeFocused();
  await expect(page.locator("#undo")).toHaveAttribute("title", "Undo Track lock");
  await page.locator("#inspector").getByRole("button", { name: "Delete" }).click();
  await expect(page.getByText("Music is locked.").first()).toBeVisible();
  await expect(music).toHaveCount(1);
  await expect(page.getByRole("button", { name: /^Remove Music/ })).toBeDisabled();
  await page.locator("#undo").click();
  await expect(lock).toHaveAttribute("aria-pressed", "false");
  await page.locator("#inspector").getByRole("button", { name: "Delete" }).click();
  await expect(music).toHaveCount(0);
});

test("export dialog: smart default, progress, show in folder", async ({ page }) => {
  await start(page);
  await importAndAppend(page);
  await page.getByRole("button", { name: "Export" }).first().click();
  const dlg = page.getByRole("dialog", { name: "Export" });
  await expect(dlg).toBeVisible();
  await expect(dlg.getByRole("radio", { name: /^YouTube 1080p 1920×1080, H\./ })).toBeChecked();
  await expect(dlg.getByLabel("File name")).toHaveValue("Untitled project.mp4");
  await expect(dlg).toContainText("Encoder: Auto");
  await dlg.getByRole("button", { name: "Export", exact: true }).click();
  await expect(dlg.locator("#export-status")).toContainText("Exported to Videos\\Untitled project.mp4", { timeout: 10_000 });
  await expect(dlg.getByRole("button", { name: "Show in folder" })).toBeVisible();
});

for (const size of [
  { width: 1280, height: 720 },
  { width: 1920, height: 1200 },
]) {
  test(`editor fits ${size.width}x${size.height} with no overflow`, async ({ page }) => {
    await page.setViewportSize(size);
    await start(page);
    await importAndAppend(page);
    const bad = await page.evaluate(() => {
      const out: string[] = [];
      const de = document.documentElement;
      if (de.scrollWidth > innerWidth || de.scrollHeight > innerHeight) out.push(`page ${de.scrollWidth}x${de.scrollHeight}`);
      for (const el of document.querySelectorAll<HTMLElement>(".bar, .bin, .viewer, .inspector, .timeline, .tl-bar, .transport, #preview")) {
        const r = el.getBoundingClientRect();
        if (r.right > innerWidth + 0.5 || r.bottom > innerHeight + 0.5 || r.width < 1 || r.height < 1) out.push(`${el.className || el.id} ${JSON.stringify(r)}`);
      }
      return out;
    });
    expect(bad).toEqual([]);
    const preview = (await page.locator("#preview").boundingBox())!;
    expect(preview.width).toBeGreaterThan(400);
  });
}

for (const theme of ["dark", "light"] as const) {
  test(`axe: welcome and editor (${theme})`, async ({ page }) => {
    await page.addInitScript((t) => localStorage.setItem("theme", t), theme);
    await page.goto("/");
    await page.waitForTimeout(800); // let entrance animations settle before axe
    const serious = async () =>
      (await new AxeBuilder({ page }).analyze()).violations
        .filter((v) => ["serious", "critical"].includes(v.impact ?? ""))
        .map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`);
    expect(await serious()).toEqual([]);
    await page.getByRole("button", { name: "Start editing" }).click();
    await importAndAppend(page);
    await page.locator("#tl-clips li").first().waitFor({ state: "attached" });
    await page.getByRole("button", { name: "Add title", exact: true }).click();
    expect(await serious()).toEqual([]);
    await page.getByRole("button", { name: "Export" }).first().click();
    expect(await serious()).toEqual([]);
  });
}
