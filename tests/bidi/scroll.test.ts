// Scrolling the document: the viewport moves over it. What scripts see is in
// fixtures/js-scroll, a page that scrolls itself and writes down what
// happens; its final state is compared with the golden of a page that
// Chromium wrote out in that state (fixtures/js-scroll/README.md). The rest
// is how input and screenshots follow the viewport.

import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { PNG } from "pngjs";
import { click } from "../support/actions";
import type { Json } from "../support/bidi";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const BLUE = [28, 75, 184];
const RED = [224, 58, 47];

let kasumi: Kasumi;
let server: FixtureServer;
let context: string;
beforeAll(async () => {
  server = await serveFixture("js-scroll");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});
// The page as it is once it has stopped scrolling itself: a box at the top
// (#first), one 2100px down (#target), one 1900px to the right of that
// (#wide) and one fixed in the viewport (#pinned).
beforeEach(async () => {
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/after.html`, wait: "complete" });
  await evaluate(`globalThis.seen = [];
    addEventListener("click", (event) => seen.push([event.target.id, event.clientX, event.clientY, event.pageX, event.pageY].join(" ")));
    addEventListener("scroll", () => seen.push("scroll " + scrollY));
    0`);
});

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
    serializationOptions: { maxObjectDepth: 0 },
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

const seen = () => evaluate("seen.splice(0).join()");
const at = () => evaluate("scrollX + ' ' + scrollY");
/** Lets the event loop tell the page that it has been scrolled. */
const settle = () => evaluate("new Promise((resolve) => setTimeout(resolve, 20))");

async function node(selector: string): Promise<Json> {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  return nodes[0];
}

const scrollIntoView = async (selector: string, options: Json = {}) => {
  const element = { type: "element", element: { sharedId: (await node(selector)).sharedId } };
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "none", id: "none", actions: [{ type: "scrollIntoView", element, ...options }] }],
  });
};

const clickAt = (x: number, y: number) =>
  kasumi.bidi.send("input.performActions", {
    context,
    actions: [
      {
        type: "pointer",
        id: "mouse",
        parameters: { pointerType: "mouse" },
        actions: [
          { type: "pointerMove", x, y },
          { type: "pointerDown", button: 0 },
          { type: "pointerUp", button: 0 },
        ],
      },
    ],
  });

async function capture(options: object = {}) {
  const { data } = await kasumi.bidi.send("browsingContext.captureScreenshot", { context, ...options });
  const png = PNG.sync.read(Buffer.from(data, "base64"));
  const pixel = (x: number, y: number) => [...png.data.subarray((y * png.width + x) * 4, (y * png.width + x) * 4 + 3)];
  return { width: png.width, height: png.height, pixel };
}

test("a page that scrolls itself and writes down what happens ends up like Chromium's", async () => {
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
  const finished = await kasumi.bidi.send("script.evaluate", {
    expression: "done",
    target: { context },
    awaitPromise: true,
  });
  expect(finished.result).toEqual({ type: "number", value: 47 });
  await expectA11yToMatchGolden(kasumi.bidi, context, "js-scroll", "after");
  expect(kasumi.stderrLines()).toEqual([]);
}, 20000);

test("the scrollIntoView action moves the viewport like Element.scrollIntoView()", async () => {
  await scrollIntoView("#target");
  expect(await at()).toBe("0 2100");
  await settle();
  expect(await seen()).toBe("scroll 2100");
  await scrollIntoView("#target", { block: "center" });
  expect(await at()).toBe("0 1638");
  await scrollIntoView("#target", { block: "end" });
  expect(await at()).toBe("0 1176");
  await scrollIntoView("#wide", { block: "nearest", inline: "start" });
  expect(await at()).toBe("720 1176");
  await scrollIntoView("#first");
  // Across the page it is "nearest": back to where the box is.
  expect(await at()).toBe("0 0");
  // A box that is fixed in the viewport is where it is.
  await evaluate("scrollTo(0, 400)");
  await scrollIntoView("#pinned");
  expect(await at()).toBe("0 400");
});

test("onlyIfNecessary leaves a box that is in view where it is", async () => {
  await evaluate("scrollTo(0, 1500)");
  await scrollIntoView("#target", { onlyIfNecessary: true });
  expect(await at()).toBe("0 1500");
  await scrollIntoView("#target", { onlyIfNecessary: true, block: "center" });
  expect(await at()).toBe("0 1500");
  await scrollIntoView("#target", { onlyIfNecessary: false, block: "center" });
  expect(await at()).toBe("0 1638");
  // Half out of the viewport is not in view.
  await evaluate("scrollTo(0, 2150)");
  await scrollIntoView("#target", { onlyIfNecessary: true, block: "center" });
  expect(await at()).toBe("0 1638");
  // Out of view: it comes in the way that was asked for.
  await evaluate("scrollTo(0, 0)");
  await scrollIntoView("#target", { onlyIfNecessary: true, block: "end" });
  expect(await at()).toBe("0 1176");
});

test("the pointer is in the viewport, wherever the document is scrolled to", async () => {
  await evaluate("scrollTo(0, 2100)");
  await clickAt(10, 20);
  expect(await seen()).toEndWith("target 10 20 10 2120");
  // What is fixed in the viewport is hit where it is seen.
  await clickAt(540, 50);
  expect(await seen()).toBe("pinned 540 50 540 2150");
  await evaluate("scrollTo(0, 3000)");
  await clickAt(540, 50);
  expect(await seen()).toEndWith("pinned 540 50 540 3050");
});

test("an element outside the viewport is clicked without scrolling to it", async () => {
  await click(kasumi.bidi, context, await node("#target"));
  expect(await seen()).toBe("target 50 2150 50 2150");
  await evaluate("scrollTo(0, 3000)");
  await click(kasumi.bidi, context, await node("#target"));
  expect(await seen()).toEndWith("target 50 -850 50 2150");
  await click(kasumi.bidi, context, await node("#pinned"));
  expect(await seen()).toEndWith("pinned 525 35 525 3035");
  expect(await at()).toBe("0 3000");
});

test("a point before the start of the document is out of bounds", async () => {
  await evaluate("scrollTo(0, 2100)");
  // Above the viewport, and still in the document.
  await clickAt(10, -2050);
  expect(await seen()).toEndWith("first 10 -2050 10 50");
  const error = await clickAt(10, -2101).catch((e) => e);
  expect(error.code).toBe("move target out of bounds");
});

test("a screenshot of the viewport is of where the document is scrolled to", async () => {
  await evaluate("scrollTo(0, 2100)");
  const viewport = await capture();
  expect([viewport.width, viewport.height]).toEqual([1280, 1024]);
  expect(viewport.pixel(10, 10)).toEqual(BLUE);
  expect(viewport.pixel(10, 150)).toEqual([255, 255, 255]);
  expect(viewport.pixel(540, 50)).toEqual(RED);
  // The whole document, with what is fixed where the viewport is.
  const document = await capture({ origin: "document" });
  expect([document.width, document.height]).toEqual([1280, 4200]);
  expect(document.pixel(10, 10)).toEqual(BLUE);
  expect(document.pixel(10, 2110)).toEqual(BLUE);
  expect(document.pixel(540, 2150)).toEqual(RED);
  expect(document.pixel(540, 50)).toEqual([255, 255, 255]);
});

test("a new document starts at the top", async () => {
  await evaluate("scrollTo(0, 2100)");
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/after.html`, wait: "complete" });
  expect(await evaluate("scrollX + ' ' + scrollY")).toBe("0 0");
});

// ---- The wheel. What is expected is what Chromium 159 does with the same
// input (a mouse wheel event from CDP) on the same page.

const wheel = (action: Json) =>
  kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "wheel", id: "wheel", actions: [{ type: "scroll", ...action }] }],
  });

const WATCH_WHEEL = `globalThis.mode = "";
  addEventListener("wheel", (e) => seen.push(["wheel", e.target.id || e.target.localName, e.deltaX, e.deltaY, e.deltaZ, e.deltaMode, e.clientX, e.clientY, e.pageY, e.bubbles, e.cancelable, e.composed, e.isTrusted, e.buttons, e.constructor.name, e instanceof MouseEvent].join(" ")));
  const prevent = (name) => (e) => { if (mode === name) { e.preventDefault(); seen.push("prevented " + e.defaultPrevented); } };
  document.getElementById("first").addEventListener("wheel", prevent("element"));
  document.addEventListener("wheel", prevent("document"));
  document.addEventListener("wheel", prevent("active"), { passive: false });
  0`;

/** Turns the wheel, and says what the page saw and where it is scrolled to. */
async function turn(x: number, y: number, deltaX: number, deltaY: number, mode = "") {
  await evaluate(`mode = ${JSON.stringify(mode)}; seen.splice(0); 0`);
  await wheel({ x, y, deltaX, deltaY });
  await settle();
  return [await seen(), await at()];
}

test("the wheel scrolls the document, after a wheel event where it turned", async () => {
  await evaluate(WATCH_WHEEL);
  expect(await turn(50, 50, 0, 300)).toEqual([
    "wheel first 0 300 0 0 50 50 50 true true true true 0 WheelEvent true,scroll 300",
    "0 300",
  ]);
  expect(await turn(50, 50, 0, 250)).toEqual([
    "wheel spacer 0 250 0 0 50 50 350 true true true true 0 WheelEvent true,scroll 550",
    "0 550",
  ]);
  expect(await turn(600, 400, 0, -100)).toEqual([
    "wheel spacer 0 -100 0 0 600 400 950 true true true true 0 WheelEvent true,scroll 450",
    "0 450",
  ]);
  expect((await turn(600, 400, 200, 0))[1]).toBe("200 450");
  expect((await turn(600, 400, -50, 40))[1]).toBe("150 490");
  // At the end of the document the wheel turns, and nothing moves.
  expect((await turn(600, 400, 0, 99999))[1]).toBe("150 3176");
  expect(await turn(600, 400, 0, 100)).toEqual([
    "wheel tail 0 100 0 0 600 400 3576 true true true true 0 WheelEvent true",
    "150 3176",
  ]);
  expect(await turn(600, 400, 0, 0)).toEqual([
    "wheel tail 0 0 0 0 600 400 3576 true true true true 0 WheelEvent true",
    "150 3176",
  ]);
});

test("a wheel event that is cancelled does not scroll, unless its listener is passive", async () => {
  await evaluate(WATCH_WHEEL);
  expect(await turn(50, 50, 0, 300, "element")).toEqual([
    "prevented true,wheel first 0 300 0 0 50 50 50 true true true true 0 WheelEvent true",
    "0 0",
  ]);
  // Listeners on the document are passive unless they say otherwise.
  expect(await turn(50, 50, 0, 300, "document")).toEqual([
    "prevented false,wheel first 0 300 0 0 50 50 50 true true true true 0 WheelEvent true,scroll 300",
    "0 300",
  ]);
  expect(await turn(50, 50, 0, 300, "active")).toEqual([
    "prevented true,wheel spacer 0 300 0 0 50 50 350 true true true true 0 WheelEvent true",
    "0 300",
  ]);
});

test("the wheel turns over an element, wherever that is", async () => {
  await evaluate(WATCH_WHEEL);
  const origin = { type: "element", element: { sharedId: (await node("#target")).sharedId } };
  await wheel({ x: 10, y: -20, deltaX: 0, deltaY: 120, origin });
  await settle();
  expect(await seen()).toBe("wheel target 0 120 0 0 60 2130 2130 true true true true 0 WheelEvent true,scroll 120");
  // Over what is fixed in the viewport, it is the document that scrolls.
  await evaluate("scrollTo(0, 3000)");
  await settle();
  await seen();
  await wheel({ x: 540, y: 50, deltaX: 0, deltaY: 100, origin: "viewport" });
  await settle();
  expect(await seen()).toStartWith("wheel pinned 0 100 0 0 540 50 3050 ");
  expect(await at()).toBe("0 3100");
  // The pointer has not moved.
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "pointer", id: "mouse", actions: [{ type: "pointerMove", x: 5, y: 5, origin: "pointer" }, { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] }],
  });
  expect(await seen()).toEndWith(" 5 5 5 3105");
  await kasumi.bidi.send("input.releaseActions", { context });
});

test("a malformed scroll action is an invalid argument", async () => {
  const good = { x: 0, y: 0, deltaX: 0, deltaY: 10 };
  for (const action of [
    { ...good, x: undefined },
    { ...good, y: 1.5 },
    { ...good, deltaX: "1" },
    { ...good, deltaY: undefined },
    { ...good, duration: -1 },
    { ...good, origin: "pointer" },
    { ...good, origin: { type: "element", element: {} } },
    { ...good, type: "pointerMove" },
  ]) {
    const error = await wheel(action).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
  expect(await at()).toBe("0 0");
  const unknown = await wheel({ ...good, origin: { type: "element", element: { sharedId: "x" } } }).catch((e) => e);
  expect(unknown.code).toBe("no such node");
  // Before the start of the document there is nothing to turn the wheel over.
  const outside = await wheel({ ...good, x: -1 }).catch((e) => e);
  expect(outside.code).toBe("move target out of bounds");
  // A wheel can pause like any other source.
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "wheel", id: "wheel", actions: [{ type: "pause", duration: 1 }] }],
  });
});

test("fragments decode UTF-8, leave missing targets alone and return to the top", async () => {
  await evaluate('document.getElementById("target").id = "日本語"');
  for (const [fragment, y, events, target] of [
    ["日本語", 2100, "scroll 2100", "日本語"],
    ["missing", 2100, "", ""],
    ["top", 0, "scroll 0", ""],
    ["%E6%97%A5%E6%9C%AC%E8%AA%9E", 2100, "scroll 2100", "日本語"],
    ["", 0, "scroll 0", ""],
  ] as const) {
    await evaluate(`location.hash = ${JSON.stringify(fragment)}`);
    await settle();
    expect(await at()).toBe("0 " + y);
    expect(await seen()).toBe(events);
    expect(await evaluate('document.querySelector(":target")?.id ?? ""')).toBe(target);
  }
});
