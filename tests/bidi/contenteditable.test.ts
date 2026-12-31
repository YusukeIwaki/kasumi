// Typing into a contenteditable element: the events of each key, and the
// text the browser inserts when the page does not cancel beforeinput.
//
// The expected event sequences were recorded from Chromium with these pages.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

// Listens on the page's document and, where there is one, on the document
// of its iframe.
const RECORD = `
  globalThis.log = [];
  const inner = document.querySelector("iframe")?.contentDocument;
  for (const target of inner ? [document, inner] : [document]) {
    for (const type of ["keydown", "keypress", "beforeinput", "input", "keyup"]) {
      target.addEventListener(type, (event) => {
        const detail = event.key ?? event.inputType + "," + event.data;
        log.push(type + ":" + (event.target.id || event.target.localName) + "(" + detail + ")" + (event.defaultPrevented ? "!" : ""));
      });
    }
  }`;

let kasumi: Kasumi;
beforeAll(async () => {
  kasumi = await launchWithSession();
});
afterAll(() => kasumi.close());

async function open(server: FixtureServer): Promise<string> {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
  return context;
}

async function evaluate(context: string, expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

// Fails until typing into a contenteditable inserts the text (and until
// Range / Selection exist, which the page uses to place the caret).
test.failing(
  "a key typed into a contenteditable is inserted, with beforeinput and input around it",
  async () => {
    const server = await serveFixture("editable-key-target");
    try {
      const context = await open(server);
      await evaluate(context, RECORD);
      await type(kasumi.bidi, context, "hi");
      expect(await evaluate(context, "log.join(' ')")).toBe(
        [
          "keydown:editor(h) keypress:editor(h) beforeinput:editor(insertText,h) input:editor(insertText,h) keyup:editor(h)",
          "keydown:editor(i) keypress:editor(i) beforeinput:editor(insertText,i) input:editor(insertText,i) keyup:editor(i)",
        ].join(" "),
      );
      await expectA11yToMatchGolden(kasumi.bidi, context, "editable-key-target", "typed");
    } finally {
      await server.stop();
    }
  },
);

// Fails until a script can reach the document of its iframe, and keys sent
// to the tab reach the focused element inside it.
test.failing(
  "keys reach the focused contenteditable inside an iframe, and a cancelled beforeinput inserts nothing",
  async () => {
    const server = await serveFixture("iframe-key-target");
    try {
      const context = await open(server);
      await evaluate(context, RECORD);
      await type(kasumi.bidi, context, "hi");
      expect(await evaluate(context, "log.join(' ')")).toBe(
        [
          "keydown:div(h) keypress:div(h) beforeinput:div(insertText,h)! keyup:div(h)",
          "keydown:div(i) keypress:div(i) beforeinput:div(insertText,i)! keyup:div(i)",
        ].join(" "),
      );
      await expectA11yToMatchGolden(kasumi.bidi, context, "iframe-key-target", "typed");
    } finally {
      await server.stop();
    }
  },
);
