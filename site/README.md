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
- Screenshots (`public/shots/`) are real captures of the debug app, off-screen, by `e2e-app/shots/site-shots.spec.mjs` (the agent's PrintWindow `screenshot`), grading four people-free Chimera frames (CC BY 4.0, Netflix; `cargo xtask fetch-media --real`, credits in `test-media/SOURCES.md` and `/credits`) tone-mapped to SDR H.264 clips with the dev ffmpeg (`zscale` + `tonemap=hable`), then cropped (`rects.json` from the spec: `client` for the hero, `preview` for the 800x450 looks, `split` for the split view) and converted to WebP with ffmpeg (`-c:v libwebp -quality 78-80`). Never use frames with people.
- `/privacy` mirrors `docs/PRIVACY.md`; keep both in step.
- No analytics, no third-party hosts, no secrets. Strict CSP in `public/_headers`.

Provided as is, no warranty. MIT (repo `LICENSE`); logos and credits art are all rights reserved (`NOTICE.md`).

A merge into `main` that changes `site/` publishes it by itself (`.github/workflows/deploy-site.yml`), once the two Cloudflare secrets named there are set.
