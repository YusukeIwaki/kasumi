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
