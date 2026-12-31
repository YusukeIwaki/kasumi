// "Open the trip notes and add a word to the second line."
//
// The text is painted on a canvas; the line under the caret is announced in
// a live region. Keys go to a contenteditable inside an iframe that the page
// builds itself. Each step was checked against Chromium: it reaches the same
// tree as the page that starts in that state.

import { afterAll, beforeAll, test } from "bun:test";
import { type } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const ARROW_DOWN = "\uE015";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture("canvas-doc");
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

// Fails until the page starts: it needs a 2D canvas context and the document
// of its iframe, and keys sent to the tab have to reach the focused element
// inside that iframe.
test.failing("the down arrow moves the caret, and the line is announced", async () => {
  await type(kasumi.bidi, context, ARROW_DOWN);
  await expectA11yToMatchGolden(kasumi.bidi, context, "canvas-doc", "at-line-2");
});

test.failing("typed text goes into the line under the caret", async () => {
  await type(kasumi.bidi, context, "Hi ");
  await expectA11yToMatchGolden(kasumi.bidi, context, "canvas-doc", "typed");
});
