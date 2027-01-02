// "Open the clips page and press Play."
//
// A page that calls play() and the rest of the media API on a video and an
// audio element before it draws its list (fixtures/media-play). The media
// elements are stubs: the script goes on, and no media is fetched.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { click, locateByRole, waitFor } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture("media-play");
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

test("the script that calls play() draws the rest of the page", async () => {
  // The last thing the script does is to write the paragraph.
  await expectA11yToMatchGolden(kasumi.bidi, context, "media-play", "index");
});

test("a script that waits for play() goes on", async () => {
  const [button] = await locateByRole(kasumi.bidi, context, "button", { name: "Play" });
  await click(kasumi.bidi, context, button!);
  // Chromium ends in "Cannot play" here: the clip is missing, and play() is
  // rejected. The stub resolves (docs/engine.md, "メディア要素").
  const asked = await waitFor(async () => (await locateByRole(kasumi.bidi, context, "button", { name: "Asked to play" }))[0]);
  expect(asked).toBeDefined();
});

test("no media is fetched", async () => {
  const requested = (await (await fetch(`${server.origin}/requests`)).json()) as string[];
  // (Every test of this process that serves the fixture is in the list.)
  expect([...new Set(requested)]).toEqual(["/"]);
});
