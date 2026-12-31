// IntersectionObserver. The page observes boxes, changes the document and
// writes down each notification, so what it looks like depends on when one
// looks. Its final state is compared with the golden of a page that Chromium
// wrote out in that state (fixtures/js-intersection/README.md).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("js-intersection");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

test("a page that writes down what its observers are told ends up like Chromium's", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
  const finished = await kasumi.bidi.send("script.evaluate", {
    expression: "done",
    target: { context },
    awaitPromise: true,
  });
  expect(finished.result).toEqual({ type: "number", value: 48 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-intersection", "after");
  expect(kasumi.stderrLines()).toEqual([]);
}, 20000);

test("a document without observed targets is not looked at", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/after.html`, wait: "complete" });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression: `(async () => {
      const seen = [];
      const observer = new IntersectionObserver((entries) => seen.push(entries.length));
      const box = document.getElementById("top");
      observer.observe(box);
      await new Promise((resolve) => setTimeout(resolve, 50));
      observer.disconnect();
      box.style.display = "none";
      await new Promise((resolve) => setTimeout(resolve, 50));
      return seen.join();
    })()`,
    target: { context },
    awaitPromise: true,
  });
  expect(result.result).toEqual({ type: "string", value: "1" });
});
