// ResizeObserver. The page observes boxes, changes the document and writes
// down each notification, so what it looks like depends on when one looks.
// Its final state is compared with the golden of a page that Chromium wrote
// out in that state (fixtures/js-resize/README.md).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("js-resize");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

test("a page that writes down what its observers are told ends up like Chromium's", async () => {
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
  expect(finished.result).toEqual({ type: "number", value: 31 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-resize", "after");
  expect(kasumi.stderrLines()).toEqual([]);
}, 20000);

test("sizes are told before intersections, and both kinds of observer can watch one document", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/after.html`,
    wait: "complete",
  });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression: `(async () => {
      const seen = [];
      const box = document.getElementById("padded");
      const crossing = new IntersectionObserver(() => seen.push("intersection"));
      const sizing = new ResizeObserver(() => seen.push("resize"));
      crossing.observe(box);
      sizing.observe(box);
      await new Promise((resolve) => setTimeout(resolve, 50));
      // Stopping one kind leaves the other watching.
      crossing.disconnect();
      box.style.height = "200px";
      await new Promise((resolve) => setTimeout(resolve, 50));
      sizing.disconnect();
      box.style.height = "300px";
      await new Promise((resolve) => setTimeout(resolve, 50));
      return seen.join();
    })()`,
    target: { context },
    awaitPromise: true,
  });
  expect(result.result).toEqual({ type: "string", value: "resize,intersection,resize" });
});

test("an observer looks at the box it was asked for and stops after unobserve", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/after.html`,
    wait: "complete",
  });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression: `(async () => {
      const seen = [];
      const box = document.getElementById("padded");
      const content = new ResizeObserver(() => seen.push("content"));
      const border = new ResizeObserver(() => seen.push("border"));
      const wait = () => new Promise((resolve) => setTimeout(resolve, 50));
      content.observe(box);
      border.observe(box, { box: "border-box" });
      await wait();
      box.style.padding = "12px";
      await wait();
      content.disconnect();
      border.unobserve(box);
      box.style.width = "20px";
      await wait();
      return seen.join();
    })()`,
    target: { context },
    awaitPromise: true,
  });
  expect(result.result).toEqual({ type: "string", value: "content,border,border" });
});
