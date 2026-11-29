# Editelier website

Astro static landing page for https://editelier.pages.dev (Cloudflare Pages, direct upload, D18). House kit copies in `src/styles`, `src/scripts`, `src/components/credits` (re-copy from `_house`, don't patch).

```
npm ci --ignore-scripts
npm run check      # astro check + eslint + vitest (_headers)
npm run build      # dist/
npx playwright test   # headless: axe dark/light at 375 + 1280, overflow, reduced motion, download link, logo
npx wrangler pages deploy dist --project-name editelier --branch main
```

- Download links: `src/site.ts` (`DOWNLOAD_URL` = releases/latest). Update `VERSION` and the install steps with each release.
- Screenshots (`public/shots/`) are real captures of the debug app via the `e2e-app` harness off-screen, with `test-media/cfr30_1080p_h264_aac.mp4`: the WebView UI from WebDriver plus the wgpu preview from the agent's `screenshot` (PrintWindow), composited and converted to WebP with ffmpeg.
- `/privacy` mirrors `docs/PRIVACY.md`; keep both in step.
- No analytics, no third-party hosts, no secrets. Strict CSP in `public/_headers`.

Provided as is, no warranty. MIT (repo `LICENSE`); logos and credits art are all rights reserved (`NOTICE.md`).
