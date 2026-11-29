import { defineConfig } from "astro/config";

export default defineConfig({
  // Pairs with wrangler.jsonc html_handling "drop-trailing-slash": /about -> about.html, no trailing-slash redirects.
  trailingSlash: "never",
  build: {
    format: "file",
    // 0 = never inline assets as data: URIs or inline scripts. The CSP is script-src 'self' (no 'unsafe-inline'),
    // so any script Astro inlines into the HTML would be blocked. Keep it 0.
    assetsInlineLimit: 0,
  },
  vite: { build: { assetsInlineLimit: 0 } },
});
