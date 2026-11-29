import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "e2e",
  reporter: "list",
  use: { baseURL: "http://127.0.0.1:4329", headless: true },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: "npm run build && npm run preview -- --host 127.0.0.1 --port 4329",
    url: "http://127.0.0.1:4329",
    timeout: 180_000, // build + preview on slow machines
    reuseExistingServer: !process.env.CI,
  },
});
