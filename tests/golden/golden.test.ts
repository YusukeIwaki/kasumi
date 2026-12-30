// Compares kasumi with the Chromium goldens of every fixture.
//
// Pages marked "failing" in fixture.json are expected not to match yet: the
// test passes while they fail, and fails once they match, which is the signal
// to flip them to "pass". On a mismatch the actual output is written next to
// the golden as <page>.actual.a11y.txt / <page>.actual.png.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { type AXNode, format } from "../support/a11y";
import { goldenPath, listFixtures, loadFixture } from "../support/fixture";
import { DEFAULT_THRESHOLD, compareImages } from "../support/image";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

for (const name of listFixtures()) {
  const fixture = await loadFixture(name);

  describe(`fixture ${name}`, () => {
    let server: FixtureServer;
    let kasumi: Kasumi;
    beforeAll(async () => {
      server = await serveFixture(name);
      kasumi = await launchWithSession();
    });
    afterAll(async () => {
      await kasumi.close();
      await server.stop();
    });

    async function open(path: string): Promise<string> {
      const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
      await kasumi.bidi.send("browsingContext.navigate", {
        context,
        url: server.origin + path,
        wait: "complete",
      });
      return context;
    }

    for (const page of fixture.pages) {
      const a11yTest = page.a11y === "pass" ? test : test.failing;
      a11yTest(`${page.name}: accessibility tree matches Chromium`, async () => {
        const context = await open(page.path);
        const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
        const actual = format(root as AXNode);
        const golden = await Bun.file(goldenPath(name, page.name, "a11y.txt")).text();
        if (actual !== golden) {
          await Bun.write(
            goldenPath(name, page.name, "a11y.txt").replace(".a11y.txt", ".actual.a11y.txt"),
            actual,
          );
        }
        expect(actual).toBe(golden);
      });

      const imageTest = page.image === "pass" ? test : test.failing;
      imageTest(`${page.name}: screenshot roughly matches Chromium`, async () => {
        const context = await open(page.path);
        const { data } = await kasumi.bidi.send("browsingContext.captureScreenshot", { context });
        const actual = Buffer.from(data, "base64");
        const golden = await Bun.file(goldenPath(name, page.name, "png")).bytes();
        const diff = compareImages(actual, golden);
        const threshold = page.imageThreshold ?? DEFAULT_THRESHOLD;
        if (diff.error || diff.score > threshold) {
          await Bun.write(
            goldenPath(name, page.name, "png").replace(".png", ".actual.png"),
            actual,
          );
        }
        expect(diff.error).toBeUndefined();
        expect(diff.score).toBeLessThanOrEqual(threshold);
      });
    }
  });
}
