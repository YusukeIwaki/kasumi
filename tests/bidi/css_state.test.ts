// The pseudo-classes that depend on the focus: :focus, :focus-within and
// :focus-visible, seen through what `display: none` hides. The expected
// lists are what Chromium shows after the same clicks.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { click, type } from "../support/actions";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `<style>
  #field:focus + .a { display: none }
  #other:focus + .b { display: none }
  .c:focus-within > .gone { display: none }
  #field:focus-visible ~ .e { display: none }
  #button:focus ~ .f { display: none }
  #button:focus-visible ~ .g { display: none }
  form:has(:focus) > .i { display: none }
  body:focus-within > .k { display: none }
  #box:focus-visible ~ .m { display: none }
  </style>
  <form class="c"><input id="field"><span class="a">a</span><input id="other"><span class="b">b</span>
  <span class="gone">c</span><span class="e">e</span><button id="button" type="button">Button</button>
  <input type="checkbox" id="box"><span class="f">f</span><span class="g">g</span><span class="i">i</span>
  <span class="m">m</span></form>
  <p class="k">k</p>`;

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
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

async function clickOn(selector: string) {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  await click(kasumi.bidi, context, nodes[0]);
}

/** The one-letter texts that are in the accessibility tree, in order. */
async function shown(): Promise<string> {
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  let letters = "";
  const walk = (ax: Json) => {
    if (ax.role === "StaticText" && /^[a-z]$/.test(ax.name)) letters += ax.name;
    for (const child of ax.children ?? []) walk(child);
  };
  walk(root);
  return letters;
}

test("without focus, no focus pseudo-class matches", async () => {
  expect(await shown()).toBe("abcefgimk");
});

test("a focused text field matches :focus and :focus-visible, its ancestors :focus-within", async () => {
  await clickOn("#field");
  expect(await shown()).toBe("bfgm");
});

test("a button focused with the mouse matches :focus, but not :focus-visible", async () => {
  await clickOn("#button");
  expect(await shown()).toBe("abegm");
  await clickOn("#box");
  expect(await shown()).toBe("abefgm");
});

test("the style follows the focus when a script moves or removes it", async () => {
  await clickOn("#field");
  await evaluate("document.getElementById('other').focus()");
  expect(await shown()).toBe("aefgm");
  await evaluate("document.activeElement.blur()");
  expect(await shown()).toBe("abcefgimk");
});

test("querySelector sees the focus too", async () => {
  await clickOn("#field");
  expect(await evaluate("document.querySelector(':focus').id")).toBe("field");
  expect(await evaluate("document.querySelector('form:focus-within') !== null")).toBe(true);
  expect(await evaluate("document.querySelectorAll('span:has(+ :focus)').length")).toBe(0);
});

test("Tab focus and pointer focus update inherited visibility through nested selectors", async () => {
  await evaluate(`document.body.innerHTML = '<style>div:has(> :is(button:focus-visible)) span {visibility:hidden}</style><div><button>A</button><span><b>x</b></span></div><button>B</button>'`);
  expect(await shown()).toBe("x");
  await type(kasumi.bidi, context, "\uE004");
  expect(await shown()).toBe("");
  await type(kasumi.bidi, context, "\uE004");
  expect(await shown()).toBe("x");
  await clickOn("div button");
  expect(await shown()).toBe("x");
  await type(kasumi.bidi, context, "a");
  expect(await shown()).toBe("");
});

test("editing a sheet replaces the state dependencies of the previous rules", async () => {
  await evaluate(`document.body.innerHTML = '<style id="rules">input:focus + span {display:none}</style><button>A</button><span>x</span>'`);
  await clickOn("button");
  expect(await shown()).toBe("x");
  await evaluate(`document.querySelector('#rules').textContent = 'button:focus + span {display:none}'`);
  expect(await shown()).toBe("");
  await evaluate("document.activeElement.blur()");
  expect(await shown()).toBe("x");
  await clickOn("button");
  expect(await shown()).toBe("");
});
