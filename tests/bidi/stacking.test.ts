// Hit testing follows the painting order: of two elements that overlap, the
// click goes to the one that is painted on top, which z-index decides.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `<style>
  body { margin: 0 }
  .box { position: absolute; width: 200px; height: 200px }
  </style>
  <div class="box" id="first" style="left: 0; top: 0; z-index: 2"></div>
  <div class="box" id="second" style="left: 100px; top: 100px; z-index: 1"></div>

  <div class="box" id="early" style="left: 400px; top: 0"></div>
  <div class="box" id="late" style="left: 500px; top: 100px"></div>

  <div class="box" id="context" style="left: 800px; top: 0; z-index: 1">
    <div class="box" id="inner" style="left: 0; top: 0; z-index: 100"></div>
  </div>
  <div class="box" id="above" style="left: 900px; top: 100px; z-index: 2"></div>

  <div class="box" id="behind" style="left: 0; top: 400px; z-index: -1"></div>
  <div id="flow" style="margin-top: 500px; width: 300px; height: 200px"></div>

  <div class="box" id="backdrop" style="left: 400px; top: 400px; width: 400px; height: 400px; z-index: 10"></div>
  <button class="box" id="dialog-button" style="left: 500px; top: 500px; width: 100px; height: 50px; z-index: 11">OK</button>
  <button class="box" id="covered" style="left: 650px; top: 500px; width: 100px; height: 50px">Covered</button>`;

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
  await evaluate(`document.body.innerHTML = ${JSON.stringify(PAGE)};
    globalThis.clicked = [];
    document.addEventListener("click", (event) => clicked.push(event.target.id))`);
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

/** The id of the element a click at the point goes to. */
async function clickAt(x: number, y: number): Promise<string> {
  await kasumi.bidi.send("input.performActions", {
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
  await kasumi.bidi.send("input.releaseActions", { context });
  return (await evaluate("clicked.pop()")) as string;
}

test("the higher z-index is on top, whatever the order in the document", async () => {
  expect(await clickAt(150, 150)).toBe("first");
  expect(await clickAt(250, 250)).toBe("second");
});

test("without z-index, the later positioned box is on top", async () => {
  expect(await clickAt(550, 150)).toBe("late");
  expect(await clickAt(450, 50)).toBe("early");
});

test("a z-index does not reach out of its stacking context", async () => {
  expect(await clickAt(950, 150)).toBe("above");
  expect(await clickAt(850, 50)).toBe("inner");
});

test("a negative z-index is behind what is in the flow", async () => {
  expect(await clickAt(100, 550)).toBe("flow");
  expect(await clickAt(100, 450)).toBe("behind");
});

test("a button under an overlay cannot be clicked, one above it can", async () => {
  expect(await clickAt(700, 525)).toBe("backdrop");
  expect(await clickAt(550, 525)).toBe("dialog-button");
});
