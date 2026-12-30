// "Check how the rain clouds will move over Fukuoka."

import { afterAll, beforeAll, expect, test } from "bun:test";
import { click, clickAndWaitForLoad, locateByRole } from "../support/actions";
import { expectA11yToMatchGolden, expectScreenshotToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
let kasumi: Kasumi;
beforeAll(async () => {
  server = await serveFixture("weather-radar");
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext.load"] });
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

let context: string;

test("stepping the radar forward shows the rain 30 minutes ahead", async () => {
  const { bidi } = kasumi;
  ({ context } = await bidi.send("browsingContext.create", { type: "tab" }));
  await bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });

  const [radarLink] = await locateByRole(bidi, context, "link", { name: "雨雲の動きを見る" });
  await clickAndWaitForLoad(bidi, context, radarLink!);
  const { contexts } = await bidi.send("browsingContext.getTree");
  expect(contexts[0].url).toBe(`${server.origin}/radar.html`);
  await expectA11yToMatchGolden(bidi, context, "weather-radar", "radar");

  const [next] = await locateByRole(bidi, context, "button", { name: "次の時刻" });
  for (let step = 0; step < 3; step++) await click(bidi, context, next!);

  // Same state as loading /radar.html?frame=3 directly, except that the clicked
  // button keeps focus (checked against Chromium).
  await expectA11yToMatchGolden(bidi, context, "weather-radar", "radar-frame-3", (golden) =>
    golden.replace('button "次の時刻"\n', 'button "次の時刻" focused\n'),
  );
});

// Fails as long as the image of this page does (fixture.json).
test.failing("the radar looks like it does in Chromium", async () => {
  await expectScreenshotToMatchGolden(kasumi.bidi, context, "weather-radar", "radar-frame-3");
});
