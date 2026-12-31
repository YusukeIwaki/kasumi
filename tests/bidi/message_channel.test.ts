// MessageChannel. The page posts messages between ports and writes
// down each notification, so what it looks like depends on when one looks.
// Its final state is compared with the golden of a page that Chromium wrote
// out in that state (fixtures/js-message-channel/README.md).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("js-message-channel");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

test("a page that writes down the messages its ports receive ends up like Chromium's", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
  const finished = await kasumi.bidi.send("script.evaluate", {
    expression: "done",
    target: { context },
    awaitPromise: true,
  });
  expect(finished.result).toEqual({ type: "number", value: 19 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-message-channel", "after");
  expect(kasumi.stderrLines()).toEqual([]);
}, 20000);
