// "Read the stock list and change a quantity."
//
// The cells are painted on a canvas, so the page is read one cell at a time:
// the name box says where the selection is, the formula bar what is in it.
// Each step was checked against Chromium: it reaches the same tree as the
// page that starts in that state.

import { afterAll, beforeAll, test } from "bun:test";
import { KEYS, type } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const ARROW_RIGHT = "\uE014";
const ARROW_DOWN = "\uE015";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture("canvas-sheet");
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

// Fails until the page starts: it needs a 2D canvas context, ResizeObserver,
// MessageChannel and Range / Selection.
test.failing(
  "the arrow keys move the selection, and the cell shows in the name box and the formula bar",
  async () => {
    await type(kasumi.bidi, context, ARROW_RIGHT + ARROW_DOWN + ARROW_DOWN);
    await expectA11yToMatchGolden(kasumi.bidi, context, "canvas-sheet", "at-b3");
  },
);

// Fails until typing into a contenteditable inserts the text.
test.failing("typing over a cell and pressing Enter stores the value and moves down", async () => {
  await type(kasumi.bidi, context, `42${KEYS.Enter}`);
  await expectA11yToMatchGolden(kasumi.bidi, context, "canvas-sheet", "edited");
});
