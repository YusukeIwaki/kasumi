// A parent document scripting its iframes. The page writes down what it sees
// as the iframes come to life, so what it looks like depends on when one
// looks. Its final state is compared with the golden of a page that Chromium
// wrote out in that state (fixtures/iframe-script/README.md).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("iframe-script");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

test("a page that scripts its iframes ends up like Chromium's", async () => {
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
  expect(finished.result).toEqual({ type: "number", value: 21 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "iframe-script", "after");
  expect(kasumi.stderrLines()).toEqual([]);

  // The iframes the scripts reached are the contexts of those iframes.
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree", { root: context });
  const children = contexts[0].children.map(
    (child: { url: string }) => new URL(child.url).pathname,
  );
  expect(children).toEqual(["blank", "/child.html"]);
  const blank = contexts[0].children[0].context;
  const written = await kasumi.bidi.send("script.evaluate", {
    expression: "document.body.innerHTML",
    target: { context: blank },
    awaitPromise: false,
  });
  expect(written.result.value).toBe('<p id="written">Written by the parent</p>');
}, 20000);
