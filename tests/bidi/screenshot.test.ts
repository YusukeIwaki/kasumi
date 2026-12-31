// browsingContext.captureScreenshot: the viewport, the whole document, and
// clips by box and by element.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { PNG } from "pngjs";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `<style>body { margin: 0 }</style>
  <div id="red" style="width: 200px; height: 100px; background: rgb(255, 0, 0)"></div>
  <div id="blue" style="width: 300px; height: 1500px; margin-left: 50px; background: rgb(0, 0, 255)"></div>
  <div id="gone" style="display: none"></div>`;

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("http-basics");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
  await kasumi.bidi.send("script.evaluate", {
    expression: `document.body.innerHTML = ${JSON.stringify(PAGE)}`,
    target: { context },
    awaitPromise: false,
  });
});
afterEach(() => kasumi.close());

async function capture(options: object = {}) {
  const { data } = await kasumi.bidi.send("browsingContext.captureScreenshot", { context, ...options });
  const png = PNG.sync.read(Buffer.from(data, "base64"));
  const pixel = (x: number, y: number) => [...png.data.subarray((y * png.width + x) * 4, (y * png.width + x) * 4 + 3)];
  return { width: png.width, height: png.height, pixel };
}

async function element(selector: string) {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  return { sharedId: nodes[0].sharedId };
}

test("without options, the screenshot is of the viewport", async () => {
  const shot = await capture();
  expect([shot.width, shot.height]).toEqual([1280, 1024]);
  expect(shot.pixel(10, 10)).toEqual([255, 0, 0]);
  expect(shot.pixel(60, 500)).toEqual([0, 0, 255]);
  expect(shot.pixel(1000, 500)).toEqual([255, 255, 255]);
});

test("origin document covers what is below the viewport", async () => {
  const shot = await capture({ origin: "document" });
  expect([shot.width, shot.height]).toEqual([1280, 1600]);
  expect(shot.pixel(60, 1590)).toEqual([0, 0, 255]);
});

test("a box clip cuts out a part, from the top left of the page", async () => {
  const shot = await capture({ clip: { type: "box", x: 150, y: 50, width: 100, height: 80 } });
  expect([shot.width, shot.height]).toEqual([100, 80]);
  expect(shot.pixel(10, 10)).toEqual([255, 0, 0]);
  expect(shot.pixel(60, 10)).toEqual([255, 255, 255]);
  expect(shot.pixel(60, 70)).toEqual([0, 0, 255]);
});

test("a clip is cut off at the edge of the viewport, or of the document", async () => {
  const clip = { type: "box", x: 0, y: 1000, width: 2000, height: 500 };
  const inViewport = await capture({ clip });
  expect([inViewport.width, inViewport.height]).toEqual([1280, 24]);
  const inDocument = await capture({ clip, origin: "document" });
  expect([inDocument.width, inDocument.height]).toEqual([1280, 500]);
});

test("an element clip is the box of the element", async () => {
  const red = await capture({ clip: { type: "element", element: await element("#red") } });
  expect([red.width, red.height]).toEqual([200, 100]);
  expect(red.pixel(199, 99)).toEqual([255, 0, 0]);
  const blue = await capture({ clip: { type: "element", element: await element("#blue") }, origin: "document" });
  expect([blue.width, blue.height]).toEqual([300, 1500]);
});

test("nothing to capture is an error", async () => {
  const empty = kasumi.bidi.send("browsingContext.captureScreenshot", {
    context,
    clip: { type: "box", x: 0, y: 2000, width: 10, height: 10 },
  });
  expect(empty).rejects.toThrow("unable to capture screen");
  const hidden = kasumi.bidi.send("browsingContext.captureScreenshot", {
    context,
    clip: { type: "element", element: await element("#gone") },
  });
  expect(hidden).rejects.toThrow("unable to capture screen");
});

test("invalid options are rejected", async () => {
  const send = (options: object) => kasumi.bidi.send("browsingContext.captureScreenshot", { context, ...options });
  expect(send({ origin: "page" })).rejects.toThrow("invalid argument");
  expect(send({ clip: { type: "circle" } })).rejects.toThrow("invalid argument");
  expect(send({ clip: { type: "box", x: 0, y: 0, width: -1, height: 1 } })).rejects.toThrow("invalid argument");
  expect(send({ clip: { type: "element", element: { sharedId: "0.999999" } } })).rejects.toThrow("no such node");
});
