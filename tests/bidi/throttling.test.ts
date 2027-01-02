// Documents that no command has addressed for a while get their timers
// thinned out, the way browsers treat background tabs: about once a second,
// and no animation frames. Chromium's numbers were measured with a real
// background tab.
//
// The engine normally waits 10 seconds before it treats a document as
// unattended; the tests shorten that.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const ATTENTION = 300;

let basics: FixtureServer;
let frames: FixtureServer;
beforeAll(async () => {
  basics = await serveFixture("http-basics");
  frames = await serveFixture("iframe-basics");
});
afterAll(async () => {
  await basics.stop();
  await frames.stop();
});

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession({}, { KASUMI_ATTENTION_MS: String(ATTENTION) });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

async function evaluate(expression: string, target = context) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: false,
  });
  return result.result.value;
}

const COUNT = "globalThis.ticks = 0; setInterval(() => ticks++, 10); 0";

test("a timer of a document that gets no commands runs about once a second", async () => {
  await evaluate(COUNT);
  await Bun.sleep(ATTENTION + 2200);
  // Full speed while attended (about 30 ticks), then a tick a second.
  const ticks = (await evaluate("ticks")) as number;
  expect(ticks).toBeGreaterThanOrEqual(15);
  expect(ticks).toBeLessThan(70);
});

test("a command brings the timers of its document back to full speed", async () => {
  await evaluate(COUNT);
  await Bun.sleep(ATTENTION + 1200);
  const before = (await evaluate("ticks")) as number;
  await Bun.sleep(200);
  const after = (await evaluate("ticks")) as number;
  expect(after - before).toBeGreaterThanOrEqual(10);
});

test("a single timer of an unattended document waits for the next whole second", async () => {
  await Bun.sleep(ATTENTION + 100);
  // Setting the timer attends the document; it is unattended again by the
  // time the timer is due.
  await evaluate(
    `{ const set = Date.now(); setTimeout(() => (globalThis.late = Date.now() - set), ${ATTENTION + 50}); } 0`,
  );
  await Bun.sleep(ATTENTION + 1300);
  const late = (await evaluate("late")) as number;
  expect(late).toBeGreaterThanOrEqual(ATTENTION + 50);
  expect(late).toBeLessThan(ATTENTION + 1200);
});

test("MessageChannel and fetch stay prompt while timers are throttled", async () => {
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${basics.origin}/length`,
    wait: "complete",
  });
  // Start both operations from a throttled timer. A command would restore attention.
  await evaluate(`
    globalThis.times = {};
    setTimeout(() => {
      const { port1, port2 } = new MessageChannel();
      const start = Date.now();
      setTimeout(() => { times.timer = Date.now() - start; }, 0);
      port2.onmessage = () => port2.postMessage("pong");
      port1.onmessage = () => { times.reply = Date.now() - start; };
      port1.postMessage("ping");
      fetch("/length").then(r => r.text()).then(() => { times.fetch = Date.now() - start; });
    }, ${ATTENTION + 50});
    0
  `);
  await Bun.sleep(ATTENTION + 1600);
  const times = JSON.parse((await evaluate("JSON.stringify(times)")) as string);
  expect(times.reply).toBeLessThan(500);
  expect(times.fetch).toBeLessThan(500);
  // Waking for a message must not also run the zero-delay timer early.
  expect(times.timer ?? Infinity).toBeGreaterThanOrEqual(500);
});

test("animation frames stop while a document is unattended, and resume", async () => {
  await evaluate(
    "globalThis.frames = 0; const frame = () => { frames++; requestAnimationFrame(frame); }; requestAnimationFrame(frame); 0",
  );
  await Bun.sleep(ATTENTION + 2500);
  expect(await evaluate("frames")).toBe(0);
  // Attended again by that command, and kept so by these.
  for (let i = 0; i < 6; i++) {
    await Bun.sleep(200);
    await evaluate("0");
  }
  expect(await evaluate("frames")).toBeGreaterThanOrEqual(1);
});

test("the timers of another context are not slowed down by a document being unattended", async () => {
  const { context: other } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await evaluate(COUNT, other);
  await evaluate(COUNT);
  for (let i = 0; i < 8; i++) {
    await Bun.sleep(150);
    await evaluate("0", other);
  }
  const [attended, unattended] = [await evaluate("ticks", other), await evaluate("ticks")];
  expect(attended as number).toBeGreaterThan(80);
  expect(unattended as number).toBeLessThan(60);
});

test("a document is not unattended while it loads, nor right after", async () => {
  // The response takes longer than the attention a command gives, and the
  // page then runs a chain of 200 zero-delay timers from its load event.
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${basics.origin}/chain?ms=${ATTENTION * 2}`,
    wait: "none",
  });
  await Bun.sleep(ATTENTION * 2 + 700);
  const title = (await evaluate("document.title")) as string;
  expect(title).toStartWith("done");
  expect(Number(title.split(" ")[1])).toBeLessThan(ATTENTION);
});

test("of the frames of a page, only the one a command addressed last is attended", async () => {
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${frames.origin}/`,
    wait: "complete",
  });
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree");
  const child = (contexts[0].children as Json[])[0]!.context;
  await evaluate(COUNT);
  // The parent would be attended for a while yet; the command for the child ends that.
  await evaluate(COUNT, child);
  for (let i = 0; i < 6; i++) {
    await Bun.sleep(150);
    await evaluate("0", child);
  }
  const inChild = (await evaluate("ticks", child)) as number;
  const inParent = (await evaluate("ticks")) as number;
  expect(inChild).toBeGreaterThan(50);
  expect(inParent).toBeLessThan(15);
});

test("an unattended document still says it is visible", async () => {
  await Bun.sleep(ATTENTION + 200);
  expect(await evaluate("document.visibilityState")).toBe("visible");
});
