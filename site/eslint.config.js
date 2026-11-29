import js from "@eslint/js";
import tseslint from "typescript-eslint";

export default tseslint.config(
  // Kit copies (src/styles, src/scripts, credits.js, public/*.js) are re-copied from _house, never patched or linted here.
  { ignores: ["dist", ".astro", "node_modules", "test-results", "playwright-report", "src/styles", "src/scripts/theme.js", "src/scripts/fireflies.js", "src/scripts/logo-resize.ts","src/components/credits/credits.js", "public"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  { files: ["scripts/**/*.mjs"], languageOptions: { globals: { URL: "readonly", console: "readonly", process: "readonly" } } },
  { files: ["tests/**/*.ts"], rules: { "@typescript-eslint/ban-ts-comment": "off" } },
);
