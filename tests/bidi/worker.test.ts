// Dedicated workers. The page talks to a worker and writes down each answer,
// so what it looks like depends on when one looks. Its final state is
// compared with the golden of a page that Chromium wrote out in that state
// (fixtures/js-worker/README.md).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("js-worker");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

const evaluate = async (context: string, expression: string) => {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
  });
  return result.result.value;
};

test("a page that writes down what its workers say ends up like Chromium's", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
  expect(await evaluate(context, "done")).toBe(25);
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-worker", "after");
  // What the workers threw and the page did not handle, as Chromium's console has it.
  expect(kasumi.stderrLines()).toEqual([
    "kasumi: console.error: Uncaught Error: boom",
    "kasumi: console.error: Uncaught Error: broken from the start",
  ]);
}, 20000);

test("a worker is not a browsing context, and ends with the document that made it", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/blank.html`,
    wait: "complete",
  });
  await evaluate(
    context,
    `new Promise((resolve) => {
       globalThis.worker = new Worker("worker.js");
       worker.onmessage = resolve;
     }).then(() => "started")`,
  );
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree", {});
  const ids = contexts.map((entry: { context: string }) => entry.context);
  expect(ids.some((id: string) => id.startsWith("worker"))).toBe(false);

  // The worker of the document that is left behind does not answer the next one.
  await evaluate(context, `worker.postMessage(["echo", "late"]), 0`);
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/blank.html?again`,
    wait: "complete",
  });
  expect(await evaluate(context, "typeof worker")).toBe("undefined");
  await kasumi.bidi.send("browsingContext.close", { context });
});
