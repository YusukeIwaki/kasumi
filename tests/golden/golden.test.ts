// Compares kasumi with the Chromium goldens of every fixture.
//
// Pages marked "failing" in fixture.json are expected not to match yet: the
// test passes while they fail, and fails once they match, which is the signal
// to flip them to "pass".

import { afterAll, beforeAll, describe, test } from "bun:test";
import { listFixtures, loadFixture } from "../support/fixture";
import {
  expectA11yToMatchGolden,
  expectScreenshotToMatchGolden,
  expectSnapshotToMatchGolden,
} from "../support/golden";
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
        await expectA11yToMatchGolden(kasumi.bidi, context, name, page.name);
      });

      const snapshotTest = page.snapshot === "pass" ? test : test.failing;
      snapshotTest(`${page.name}: snapshot for agents matches Playwright`, async () => {
        const context = await open(page.path);
        await expectSnapshotToMatchGolden(kasumi.bidi, context, name, page.name);
      });

      const imageTest = page.image === "pass" ? test : test.failing;
      imageTest(`${page.name}: screenshot roughly matches Chromium`, async () => {
        const context = await open(page.path);
        await expectScreenshotToMatchGolden(
          kasumi.bidi,
          context,
          name,
          page.name,
          page.imageThreshold,
        );
      });
    }
  });
}
