import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";

const PAGE = `
  <main id="main">
    <h1>Fruit</h1>
    <nav aria-label="Kinds">
      <a href="/apples" class="kind">Apples</a>
      <a href="/pears" class="kind">Pears</a>
    </nav>
    <section aria-label="Basket" role="region" id="basket">
      <p>Two <b>apples</b> and a pear</p>
      <button id="add">Add apples</button>
      <button id="empty" aria-label="Empty the basket">x</button>
      <input type="checkbox" id="gift"><label for="gift">Gift</label>
      <div id="hidden" style="display: none"><button>Hidden</button></div>
    </section>
  </main>`;

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("script.evaluate", {
    expression: `document.body.innerHTML = ${JSON.stringify(PAGE)}`,
    target: { context },
    awaitPromise: false,
  });
});
afterEach(() => kasumi.close());

async function locate(locator: Json, options: Json = {}): Promise<Json[]> {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator,
    ...options,
  });
  return nodes;
}

/** What the nodes are, as tag#id or tag "text". */
async function describe(nodes: Json[]): Promise<string[]> {
  const { result } = await kasumi.bidi.send("script.callFunction", {
    functionDeclaration:
      "(...nodes) => nodes.map((node) => node.localName + (node.id ? '#' + node.id : ' ' + JSON.stringify(node.textContent)))",
    arguments: nodes.map((node) => ({ sharedId: node.sharedId })),
    target: { context },
    awaitPromise: false,
  });
  return result.value.map((item: Json) => item.value);
}

const css = (value: string) => ({ type: "css", value });
const accessibility = (value: Json) => ({ type: "accessibility", value });
const innerText = (value: string, options: Json = {}) => ({ type: "innerText", value, ...options });

test("a css locator returns the matching elements in document order", async () => {
  const nodes = await locate(css("a.kind, #add"));
  expect(await describe(nodes)).toEqual(['a "Apples"', 'a "Pears"', "button#add"]);
  expect(nodes[0]).toEqual({
    type: "node",
    sharedId: expect.any(String),
    value: {
      nodeType: 1,
      childNodeCount: 1,
      localName: "a",
      namespaceURI: "http://www.w3.org/1999/xhtml",
      attributes: { href: "/apples", class: "kind" },
      shadowRoot: null,
    },
  });
});

test("a locator that matches nothing returns no nodes", async () => {
  expect(await locate(css("video"))).toEqual([]);
});

test("startNodes limit a css locator to their descendants", async () => {
  const [basket] = await locate(css("#basket"));
  const nodes = await locate(css("button, a"), { startNodes: [{ sharedId: basket!.sharedId }] });
  expect(await describe(nodes)).toEqual(["button#add", "button#empty", 'button "Hidden"']);
});

test("maxNodeCount limits the number of nodes", async () => {
  const nodes = await locate(css("button"), { maxNodeCount: 2 });
  expect(await describe(nodes)).toEqual(["button#add", "button#empty"]);
});

test("serializationOptions apply to the nodes", async () => {
  const [nav] = await locate(css("nav"), { serializationOptions: { maxDomDepth: 1 } });
  expect(nav!.value.children).toHaveLength(nav!.value.childNodeCount);
});

test("an accessibility locator finds elements by role", async () => {
  expect(await describe(await locate(accessibility({ role: "link" })))).toEqual([
    'a "Apples"',
    'a "Pears"',
  ]);
  // What is not in the accessibility tree is not found.
  expect(await describe(await locate(accessibility({ role: "button" })))).toEqual([
    "button#add",
    "button#empty",
  ]);
});

test("an accessibility locator finds elements by name, and by both", async () => {
  expect(await describe(await locate(accessibility({ name: "Add apples" })))).toEqual([
    "button#add",
  ]);
  expect(
    await describe(await locate(accessibility({ role: "button", name: "Empty the basket" }))),
  ).toEqual(["button#empty"]);
  expect(await describe(await locate(accessibility({ role: "region", name: "Basket" })))).toEqual([
    "section#basket",
  ]);
  expect(await describe(await locate(accessibility({ role: "checkbox", name: "Gift" })))).toEqual([
    "input#gift",
  ]);
  expect(await locate(accessibility({ role: "link", name: "Add apples" }))).toEqual([]);
});

test("startNodes limit an accessibility locator, and can match themselves", async () => {
  const [nav] = await locate(css("nav"));
  const startNodes = [{ sharedId: nav!.sharedId }];
  expect(await describe(await locate(accessibility({ role: "link" }), { startNodes }))).toEqual([
    'a "Apples"',
    'a "Pears"',
  ]);
  expect(
    await describe(await locate(accessibility({ role: "navigation" }), { startNodes })),
  ).toEqual(['nav "\\n      Apples\\n      Pears\\n    "']);
  expect(await locate(accessibility({ role: "button" }), { startNodes })).toEqual([]);
});

test("an innerText locator finds the deepest elements with exactly that text", async () => {
  expect(await describe(await locate(innerText("Pears")))).toEqual(['a "Pears"']);
  expect(await describe(await locate(innerText("apples")))).toEqual(['b "apples"']);
  // An element with children matches when none of them does.
  expect(await describe(await locate(innerText("Two apples and a pear")))).toEqual([
    'p "Two apples and a pear"',
  ]);
});

test("an innerText locator can ignore case", async () => {
  expect(await describe(await locate(innerText("APPLES", { ignoreCase: true })))).toEqual([
    'a "Apples"',
    'b "apples"',
  ]);
});

test("a partial innerText locator finds the deepest elements that contain the text", async () => {
  expect(await describe(await locate(innerText("apples", { matchType: "partial" })))).toEqual([
    'b "apples"',
    "button#add",
  ]);
});

test("maxDepth stops an innerText locator from descending", async () => {
  const [basket] = await locate(css("#basket"));
  const nodes = await locate(innerText("apples", { matchType: "partial", maxDepth: 0 }), {
    startNodes: [{ sharedId: basket!.sharedId }],
  });
  expect(await describe(nodes)).toEqual(["section#basket"]);
});

test("locateNodes rejects malformed parameters", async () => {
  for (const [locator, options] of [
    [{ type: "telepathy", value: "x" }, {}],
    [{ type: "css" }, {}],
    [css("a"), { maxNodeCount: 0 }],
    [css("a"), { startNodes: [] }],
    [css("a"), { startNodes: [{}] }],
    [accessibility({ role: 1 }), {}],
    [{ type: "accessibility" }, {}],
    [innerText("a", { matchType: "fuzzy" }), {}],
    [innerText("a", { maxDepth: -1 }), {}],
  ] as [Json, Json][]) {
    const error = await locate(locator, options).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
});

test("a selector that does not parse fails with invalid selector", async () => {
  expect((await locate(css("a[")).catch((e) => e)).code).toBe("invalid selector");
  expect((await locate(innerText("")).catch((e) => e)).code).toBe("invalid selector");
});

test("an unknown start node fails with no such node", async () => {
  const error = await locate(css("a"), { startNodes: [{ sharedId: "nope" }] }).catch((e) => e);
  expect(error.code).toBe("no such node");
});

test("locateNodes in an unknown context fails with no such frame", async () => {
  const error = await kasumi.bidi
    .send("browsingContext.locateNodes", { context: "nope", locator: css("a") })
    .catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("locators that are not implemented say so", async () => {
  const error = await locate({ type: "xpath", value: "//a" }).catch((e) => e);
  expect(error.code).toBe("unsupported operation");
});

test("an innerText locator ignores unrendered text even from a hidden start node", async () => {
  expect(await locate(innerText("Hidden"))).toEqual([]);
  const [hidden] = await locate(css("#hidden"));
  expect(await locate(innerText("Hidden"), { startNodes: [{ sharedId: hidden!.sharedId }] })).toEqual([]);
});
