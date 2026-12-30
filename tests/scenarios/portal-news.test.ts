// "Open the portal, click the second news headline, and look at the news page."

import { afterAll, beforeAll, expect, test } from "bun:test";
import { clickAndWaitForLoad, locateByRole } from "../support/actions";
import { expectA11yToMatchGolden, expectScreenshotToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
let kasumi: Kasumi;
beforeAll(async () => {
  server = await serveFixture("portal-news");
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext.load"] });
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

let context: string;

test("clicking the second headline opens its news page", async () => {
  const { bidi } = kasumi;
  ({ context } = await bidi.send("browsingContext.create", { type: "tab" }));
  await bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });

  const [panel] = await locateByRole(bidi, context, "tabpanel", { name: "主要" });
  const headlines = await locateByRole(bidi, context, "link", { within: panel });
  expect(headlines).toHaveLength(6);
  await clickAndWaitForLoad(bidi, context, headlines[1]!);

  const { contexts } = await bidi.send("browsingContext.getTree");
  expect(contexts[0].url).toBe(`${server.origin}/news/2`);
  await expectA11yToMatchGolden(bidi, context, "portal-news", "news-2");
});

// Fails as long as the image of this page does (fixture.json).
test.failing("the news page looks like it does in Chromium", async () => {
  await expectScreenshotToMatchGolden(kasumi.bidi, context, "portal-news", "news-2");
});
