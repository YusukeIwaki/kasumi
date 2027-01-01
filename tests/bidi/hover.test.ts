// Moving the pointer: the events of entering and leaving elements, and
// `:hover`. What is expected was recorded from Chromium with the same page
// and the same moves.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `<style>
  body { margin: 0 }
  #outer { width: 300px; height: 300px }
  #inner { width: 100px; height: 100px }
  #other { width: 300px; height: 100px }
  #tool { display: none; width: 50px; height: 20px }
  #other:hover #tool { display: block }
  </style>
  <div id="outer"><div id="inner"></div></div>
  <div id="other"><button id="tool">Remove</button></div>`;

const SCRIPT = `
  globalThis.log = [];
  const name = (node) => (node ? node.id || node.localName || "document" : "none");
  for (const type of ["pointerover", "pointerout", "pointermove", "mouseover", "mouseout", "mousemove"]) {
    document.addEventListener(type, (event) => log.push(type + ":" + name(event.target) + "(" + name(event.relatedTarget) + ")"), true);
  }
  for (const type of ["pointerenter", "pointerleave", "mouseenter", "mouseleave"]) {
    for (const element of document.querySelectorAll("[id]")) {
      element.addEventListener(type, (event) => log.push(type + "@" + element.id + "(" + name(event.relatedTarget) + ")"));
    }
  }`;

// Where the pointer goes, and what Chromium tells the page each time.
const MOVES: [number, number, string][] = [
  [50, 50, "pointerover:inner(none) pointerenter@outer(none) pointerenter@inner(none) mouseover:inner(none) mouseenter@outer(none) mouseenter@inner(none) pointermove:inner(none) mousemove:inner(none)"],
  [60, 60, "pointermove:inner(none) mousemove:inner(none)"],
  [200, 200, "pointerout:inner(outer) pointerleave@inner(outer) pointerover:outer(inner) mouseout:inner(outer) mouseleave@inner(outer) mouseover:outer(inner) pointermove:outer(none) mousemove:outer(none)"],
  [50, 350, "pointerout:outer(other) pointerleave@outer(other) pointerover:other(outer) pointerenter@other(outer) mouseout:outer(other) mouseleave@outer(other) mouseover:other(outer) mouseenter@other(outer) pointermove:other(none) mousemove:other(none)"],
  [25, 310, "pointerout:other(tool) pointerover:tool(other) pointerenter@tool(other) mouseout:other(tool) mouseover:tool(other) mouseenter@tool(other) pointermove:tool(none) mousemove:tool(none)"],
  [600, 600, "pointerout:tool(html) pointerleave@tool(html) pointerleave@other(html) pointerover:html(tool) mouseout:tool(html) mouseleave@tool(html) mouseleave@other(html) mouseover:html(tool) pointermove:html(none) mousemove:html(none)"],
];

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
  await evaluate(`document.body.innerHTML = ${JSON.stringify(PAGE)}`);
  await evaluate(SCRIPT);
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

async function moveTo(x: number, y: number) {
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [
      { type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [{ type: "pointerMove", x, y }] },
    ],
  });
}

test("moving the pointer tells the elements it enters and leaves, like Chromium", async () => {
  for (const [x, y, expected] of MOVES) {
    await moveTo(x, y);
    expect(await evaluate("log.splice(0).join(' ')")).toBe(expected);
  }
});

test(":hover matches what the pointer is over and what that is in", async () => {
  const hovered = `[...document.querySelectorAll(":hover")].map((element) => element.id || element.localName).join()`;
  expect(await evaluate(hovered)).toBe("");
  await moveTo(50, 50);
  expect(await evaluate(hovered)).toBe("html,body,outer,inner");
  await moveTo(50, 350);
  expect(await evaluate(hovered)).toBe("html,body,other");
  // What :hover shows can be clicked.
  expect(await evaluate("getComputedStyle(tool).display")).toBe("block");
  await moveTo(25, 310);
  expect(await evaluate(hovered)).toBe("html,body,other,tool");
});
