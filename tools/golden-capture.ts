// Captures goldens from Chromium: the accessibility tree and a 320x256 screenshot.
//
//   bun tools/golden-capture.ts <fixture>...     capture the named fixtures
//   bun tools/golden-capture.ts --all            capture every fixture
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.
// Goldens are never edited by hand; this tool is the only thing that writes them.

import { mkdirSync } from "node:fs";
import { dirname } from "node:path";
import puppeteer from "puppeteer-core";
import { format, fromCdp } from "../tests/support/a11y";
import { goldenPath, listFixtures, loadFixture } from "../tests/support/fixture";
import { GOLDEN_HEIGHT, GOLDEN_WIDTH } from "../tests/support/image";
import { serveFixture } from "../tests/support/server";

/** The viewport both browsers lay out in. Screenshots are scaled down from it. */
export const VIEWPORT = { width: 1280, height: 1024 };

const args = process.argv.slice(2);
const names = args.includes("--all") ? listFixtures() : args;
if (names.length === 0) {
  console.error("usage: bun tools/golden-capture.ts <fixture>... | --all");
  process.exit(2);
}

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  args: ["--no-sandbox", "--hide-scrollbars", "--font-render-hinting=none"],
});
try {
  console.log(`Chromium ${await browser.version()}`);
  for (const name of names) {
    const fixture = await loadFixture(name);
    const server = await serveFixture(name);
    try {
      for (const { name: pageName, path } of fixture.pages) {
        const page = await browser.newPage();
        await page.setViewport({ ...VIEWPORT, deviceScaleFactor: 1 });
        await page.goto(server.origin + path, { waitUntil: "networkidle0" });

        const cdp = await page.createCDPSession();
        const { nodes } = await cdp.send("Accessibility.getFullAXTree");
        const { data } = await cdp.send("Page.captureScreenshot", {
          format: "png",
          clip: { x: 0, y: 0, ...VIEWPORT, scale: GOLDEN_WIDTH / VIEWPORT.width },
        });
        await page.close();

        const a11yFile = goldenPath(name, pageName, "a11y.txt");
        mkdirSync(dirname(a11yFile), { recursive: true });
        await Bun.write(a11yFile, format(fromCdp(nodes)));
        await Bun.write(goldenPath(name, pageName, "png"), Buffer.from(data, "base64"));
        console.log(`captured ${name}/${pageName} (${GOLDEN_WIDTH}x${GOLDEN_HEIGHT})`);
      }
    } finally {
      await server.stop();
    }
  }
} finally {
  await browser.close();
}
