// Turns the built app into what the fixture serves: starts `next start`, asks
// it for every URL the fixture knows, and writes the answers under site/.
//
// The pages go on changing after their load event (hydration adds the route
// announcer, the search fetches its results), so they have no goldens of their
// own. For each, Chromium's DOM once the page is at rest is written without
// its scripts to site/after/, and the goldens are taken from those.
//
//   (cd src && npm install && npx next build) && bun capture.ts

import { cpSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { ARTICLES } from "./src/lib/articles";

const PORT = 3399;
const APP = join(import.meta.dir, "src");
const SITE = join(import.meta.dir, "site");
const QUERIES = ["ios mdm", "android"];

const urls = ["/", "/search"];
for (const keyword of QUERIES) {
  const q = new URLSearchParams({ q: keyword });
  urls.push(`/search?${q}`, `/_next/data/fixture/search.json?${q}`, `/api/search?${q}`);
}
for (const { username, slug } of ARTICLES) {
  const q = new URLSearchParams({ username, slug });
  urls.push(
    `/${username}/articles/${slug}`,
    `/_next/data/fixture/${username}/articles/${slug}.json?${q}`,
  );
}

rmSync(SITE, { recursive: true, force: true });
mkdirSync(join(SITE, "captured"), { recursive: true });
mkdirSync(join(SITE, "after"), { recursive: true });

/** The pages at rest: file name under site/after/ and the URL it is a picture of. */
const AFTER: Record<string, string> = {
  home: "/",
  "search-results": `/search?${new URLSearchParams({ q: QUERIES[0]! })}`,
  "article-first-steps": "/hinata/articles/ios-mdm-first-steps",
  "article-profile-design": "/sora/articles/ios-mdm-profile-design",
};
cpSync(join(APP, ".next/static"), join(SITE, "_next/static"), { recursive: true });

// Not through npx: killing npx would leave the server behind, and the next
// capture would then be answered by the old build.
const next = Bun.spawn(["node", "node_modules/next/dist/bin/next", "start", "-p", String(PORT)], {
  cwd: APP,
  stdout: "ignore",
});
try {
  for (let attempt = 0; ; attempt++) {
    try {
      await fetch(`http://127.0.0.1:${PORT}/`);
      break;
    } catch (error) {
      if (attempt === 100) throw error;
      await Bun.sleep(100);
    }
  }
  const manifest: Record<string, { file: string; type: string }> = {};
  for (const [index, url] of urls.entries()) {
    const response = await fetch(`http://127.0.0.1:${PORT}${url}`);
    if (!response.ok) throw new Error(`${url}: ${response.status}`);
    const type = response.headers.get("content-type")!;
    const file = `captured/${index}.${type.includes("json") ? "json" : "html"}`;
    writeFileSync(join(SITE, file), await response.text());
    manifest[url] = { file, type };
  }
  writeFileSync(join(SITE, "captured/manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
  console.log(`captured ${urls.length} responses`);

  const browser = await puppeteer.launch({
    executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
    headless: true,
    args: ["--no-sandbox"],
  });
  try {
    for (const [name, url] of Object.entries(AFTER)) {
      const page = await browser.newPage();
      await page.goto(`http://127.0.0.1:${PORT}${url}`, { waitUntil: "networkidle0" });
      const html = await page.evaluate(() => {
        for (const element of document.querySelectorAll(
          "script, link[rel=preload], link[rel=prefetch]",
        )) {
          element.remove();
        }
        return `<!DOCTYPE html>${document.documentElement.outerHTML}\n`;
      });
      writeFileSync(join(SITE, "after", `${name}.html`), html);
      await page.close();
    }
  } finally {
    await browser.close();
  }
  console.log(`wrote ${Object.keys(AFTER).length} pages at rest`);
} finally {
  next.kill();
}
