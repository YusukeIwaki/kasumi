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

async function open(path: string, expression: string) {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", { context, url: server.origin + path, wait: "complete" });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression, target: { context }, awaitPromise: true,
  });
  return { context, result: result.result };
}

test("ResizeObserver reports the initial size, resizing, hiding and showing", async () => {
  const { context, result } = await open("/", "done");
  expect(result).toEqual({ type: "number", value: 4 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-resize", "after");
});

test("ResizeObserver checks the requested box and stops after unobserve", async () => {
  const { result } = await open("/after.html", `(async () => {
    const seen = [];
    const box = document.getElementById("box");
    const content = new ResizeObserver(() => seen.push("content"));
    const border = new ResizeObserver(() => seen.push("border"));
    const wait = () => new Promise(resolve => setTimeout(resolve, 50));
    content.observe(box);
    border.observe(box, {box:"border-box"});
    await wait();
    box.style.padding = "12px";
    await wait();
    content.disconnect();
    border.unobserve(box);
    box.style.width = "20px";
    await wait();
    return seen.join();
  })()`);
  expect(result).toEqual({ type: "string", value: "content,border,border" });
});
