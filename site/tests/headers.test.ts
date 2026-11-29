// Preview servers ignore public/_headers, so check the file itself.
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";

const raw = readFileSync(new URL("../public/_headers", import.meta.url), "utf8");
const blocks: { path: string; rules: string[] }[] = [];
for (const l of raw.split(/\r?\n/)) {
  if (!l.trim() || l.trim().startsWith("#")) continue;
  if (/^\S/.test(l)) blocks.push({ path: l.trim(), rules: [] });
  else blocks.at(-1)?.rules.push(l.trim());
}
const all = blocks.find((b) => b.path === "/*")?.rules ?? [];
const csp = all.find((r) => r.startsWith("Content-Security-Policy:")) ?? "";

describe("_headers", () => {
  it("paths start with / and header lines are `Name: value`", () => {
    for (const { path, rules } of blocks) {
      expect(path).toMatch(/^\/\S*$/);
      for (const r of rules) expect(r, path).toMatch(/^[A-Za-z][A-Za-z0-9-]*: .+$/);
    }
  });
  it("CSP on /* is self-only, with no inline or remote scripts", () => {
    const script = csp.match(/script-src ([^;]+)/)?.[1];
    expect(script).toBe("'self'");
    expect(csp).toMatch(/default-src 'self'/);
    expect(csp).toMatch(/frame-ancestors 'none'/);
    expect(csp).not.toMatch(/https?:|\*/);
  });
  it("sets the house security headers", () => {
    for (const h of ["X-Content-Type-Options: nosniff", "X-Frame-Options: DENY", "Strict-Transport-Security:", "Referrer-Policy:", "Permissions-Policy:"]) {
      expect(all.some((r) => r.startsWith(h)), h).toBe(true);
    }
  });
});
