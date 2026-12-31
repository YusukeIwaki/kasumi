// How values cross between scripts and the client: RemoteValue on the way
// out, LocalValue on the way in (WebDriver BiDi, "script" module).

import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const evaluate = (expression: string, options: Json = {}) =>
  kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
    ...options,
  });

const call = (functionDeclaration: string, args: Json[] = [], options: Json = {}) =>
  kasumi.bidi.send("script.callFunction", {
    functionDeclaration,
    arguments: args,
    target: { context },
    awaitPromise: false,
    ...options,
  });

const number = (value: number | string) => ({ type: "number", value });
const string = (value: string) => ({ type: "string", value });

test.each<[string, Json]>([
  ["[1, 'a', null]", { type: "array", value: [number(1), string("a"), { type: "null" }] }],
  [
    "({ a: 1, b: { c: [2] } })",
    {
      type: "object",
      value: [
        ["a", number(1)],
        ["b", { type: "object", value: [["c", { type: "array", value: [number(2)] }]] }],
      ],
    },
  ],
  ["new Date(0)", { type: "date", value: "1970-01-01T00:00:00.000Z" }],
  [
    "new Map([['k', 1], [2, 'v']])",
    {
      type: "map",
      value: [
        ["k", number(1)],
        [number(2), string("v")],
      ],
    },
  ],
  ["new Set([1, 'a'])", { type: "set", value: [number(1), string("a")] }],
  ["/ab+c/gi", { type: "regexp", value: { pattern: "ab+c", flags: "gi" } }],
  ["/x/", { type: "regexp", value: { pattern: "x" } }],
  ["10n ** 20n", { type: "bigint", value: "100000000000000000000" }],
  ["Symbol('s')", { type: "symbol" }],
  ["() => 1", { type: "function" }],
  ["Promise.resolve(1)", { type: "promise" }],
  ["new RangeError('r')", { type: "error" }],
  ["new WeakMap()", { type: "weakmap" }],
  ["new WeakSet()", { type: "weakset" }],
  ["new Uint8Array(2)", { type: "typedarray" }],
  ["new ArrayBuffer(2)", { type: "arraybuffer" }],
  ["(function* () {})()", { type: "generator" }],
])("script.evaluate(%p) serializes the value", async (expression, expected) => {
  const result = await evaluate(expression);
  expect(result.type).toBe("success");
  expect(result.result).toEqual(expected);
});

test("maxObjectDepth limits how deep objects are serialized", async () => {
  const nested = "({ a: { b: [1] } })";
  expect((await evaluate(nested, { serializationOptions: { maxObjectDepth: 0 } })).result).toEqual({
    type: "object",
  });
  expect((await evaluate(nested, { serializationOptions: { maxObjectDepth: 1 } })).result).toEqual({
    type: "object",
    value: [["a", { type: "object" }]],
  });
});

test("an object that appears twice is serialized once, linked by internalId", async () => {
  const { result } = await evaluate("{ const a = { n: 1 }; a.self = a; a }");
  expect(result.internalId).toBeString();
  expect(result.value).toEqual([
    ["n", number(1)],
    ["self", { type: "object", internalId: result.internalId }],
  ]);
});

test("the window is serialized with its context", async () => {
  expect((await evaluate("window")).result).toEqual({ type: "window", value: { context } });
});

test("collections of nodes are serialized as nodelist and htmlcollection", async () => {
  await evaluate("document.body.innerHTML = '<p>one</p><p>two</p>'");
  const list = (await evaluate("document.querySelectorAll('p')")).result;
  expect(list.type).toBe("nodelist");
  expect(list.value.map((node: Json) => node.type)).toEqual(["node", "node"]);
  const live = (await evaluate("document.body.childNodes")).result;
  expect([live.type, live.value.length]).toEqual(["nodelist", 2]);
  const children = (await evaluate("document.body.children")).result;
  expect([children.type, children.value.length]).toEqual(["htmlcollection", 2]);
  const byTag = (await evaluate("document.getElementsByTagName('p')")).result;
  expect(byTag.type).toBe("htmlcollection");
});

test("a node is serialized with a sharedId and its own properties", async () => {
  await evaluate('document.body.innerHTML = \'<p id="x" class="a b">hi<br></p>\'');
  const { result } = await evaluate("document.querySelector('p')");
  expect(result).toEqual({
    type: "node",
    sharedId: expect.any(String),
    value: {
      nodeType: 1,
      childNodeCount: 2,
      localName: "p",
      namespaceURI: "http://www.w3.org/1999/xhtml",
      attributes: { id: "x", class: "a b" },
      shadowRoot: null,
    },
  });
  // The same node has the same sharedId every time.
  expect((await evaluate("document.getElementById('x')")).result.sharedId).toBe(result.sharedId);
  expect((await evaluate("document.body")).result.sharedId).not.toBe(result.sharedId);
});

test("maxDomDepth includes the children of a node", async () => {
  await evaluate("document.body.innerHTML = '<p>hi<br></p>'");
  const { result } = await evaluate("document.querySelector('p')", {
    serializationOptions: { maxDomDepth: 1 },
  });
  expect(result.value.children).toEqual([
    {
      type: "node",
      sharedId: expect.any(String),
      value: { nodeType: 3, childNodeCount: 0, nodeValue: "hi" },
    },
    {
      type: "node",
      sharedId: expect.any(String),
      value: {
        nodeType: 1,
        childNodeCount: 0,
        localName: "br",
        namespaceURI: "http://www.w3.org/1999/xhtml",
        attributes: {},
        shadowRoot: null,
      },
    },
  ]);
});

test("a thrown value is serialized in exceptionDetails", async () => {
  const error = await evaluate("throw new TypeError('boom')");
  expect(error.type).toBe("exception");
  expect(error.exceptionDetails).toMatchObject({
    text: "TypeError: boom",
    exception: { type: "error" },
    stackTrace: { callFrames: [] },
  });
  const thrown = await evaluate("throw { code: 7 }");
  expect(thrown.exceptionDetails.exception).toEqual({
    type: "object",
    value: [["code", number(7)]],
  });
});

test("script.evaluate rejects malformed options", async () => {
  for (const options of [
    { serializationOptions: { maxObjectDepth: -1 } },
    { serializationOptions: { maxDomDepth: "1" } },
    { resultOwnership: "mine" },
  ]) {
    const error = await evaluate("1", options).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
});

test("script.callFunction calls the function with its arguments", async () => {
  const result = await call("(a, b) => a + b", [number(1), number(2)]);
  expect(result).toMatchObject({ type: "success", result: number(3) });
  expect(result.realm).toBeString();
});

test.each<[Json]>([
  [{ type: "undefined" }],
  [{ type: "null" }],
  [string("霞")],
  [number(1.5)],
  [number("NaN")],
  [number("-0")],
  [number("Infinity")],
  [number("-Infinity")],
  [{ type: "boolean", value: false }],
  [{ type: "bigint", value: "9007199254740993" }],
  [{ type: "array", value: [number(1), { type: "array", value: [] }] }],
  [{ type: "date", value: "2026-12-31T00:00:00.000Z" }],
  [{ type: "map", value: [["k", number(1)]] }],
  [{ type: "set", value: [string("a")] }],
  [{ type: "object", value: [["k", { type: "object", value: [] }]] }],
  [{ type: "regexp", value: { pattern: "a|b", flags: "i" } }],
])("script.callFunction passes %j there and back", async (value) => {
  const result = await call("(value) => value", [value]);
  expect(result.result).toEqual(value);
});

test("a map key that is not a string is deserialized as a value", async () => {
  const result = await call("(map) => [...map.keys()].map((key) => typeof key)", [
    {
      type: "map",
      value: [
        ["s", number(1)],
        [number(2), number(3)],
      ],
    },
  ]);
  expect(result.result.value).toEqual([string("string"), string("number")]);
});

test("script.callFunction sets this", async () => {
  const result = await call("function () { return this.x * 2 }", [], {
    this: { type: "object", value: [["x", number(21)]] },
  });
  expect(result.result).toEqual(number(42));
});

test("a node goes back in by its sharedId", async () => {
  const { result: body } = await evaluate("document.body");
  const result = await call("(node) => node === document.body", [{ sharedId: body.sharedId }]);
  expect(result.result).toEqual({ type: "boolean", value: true });
});

test("an unknown sharedId fails with no such node", async () => {
  const error = await call("(node) => node", [{ sharedId: "nope" }]).catch((e) => e);
  expect(error.code).toBe("no such node");
});

test('resultOwnership "root" returns a handle that refers to the same object', async () => {
  const { result } = await evaluate("globalThis.kept = { n: 1 }", { resultOwnership: "root" });
  expect(result.handle).toBeString();
  expect(result.value).toEqual([["n", number(1)]]);

  const same = await call("(object) => object === kept", [{ handle: result.handle }]);
  expect(same.result).toEqual({ type: "boolean", value: true });
  // Without ownership, there is no handle.
  expect((await evaluate("kept")).result.handle).toBeUndefined();
});

test("script.disown releases a handle", async () => {
  const { result } = await evaluate("({})", { resultOwnership: "root" });
  await kasumi.bidi.send("script.disown", { handles: [result.handle], target: { context } });
  const error = await call("(object) => object", [{ handle: result.handle }]).catch((e) => e);
  expect(error.code).toBe("no such handle");
  // Disowning what is not owned is not an error.
  await kasumi.bidi.send("script.disown", { handles: ["nope"], target: { context } });
});

test("a function that throws gives an exception result", async () => {
  const result = await call("() => { throw new Error('no') }");
  expect(result.type).toBe("exception");
  expect(result.exceptionDetails.text).toBe("Error: no");
});

test("a function declaration that does not parse gives an exception result", async () => {
  const result = await call("(a, => a");
  expect(result.type).toBe("exception");
  expect(result.exceptionDetails.text).toStartWith("SyntaxError");
});

test("script.callFunction rejects malformed parameters", async () => {
  for (const [args, options] of [
    [[{ type: "number", value: "seven" }], {}],
    [[{ type: "teapot" }], {}],
    [[{ type: "array", value: "x" }], {}],
    [[], { this: 1 }],
    [[], { functionDeclaration: 1 }],
  ] as [Json[], Json][]) {
    const error = await call("() => 1", args, options).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
});

test("script.callFunction in an unknown context fails with no such frame", async () => {
  const error = await call("() => 1", [], { target: { context: "nope" } }).catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("script.getRealms lists the window realm of each context", async () => {
  const other = (await kasumi.bidi.send("browsingContext.create", { type: "tab" })).context;
  const { realms } = await kasumi.bidi.send("script.getRealms");
  expect(realms).toEqual([
    { realm: expect.any(String), origin: "null", type: "window", context },
    { realm: expect.any(String), origin: "null", type: "window", context: other },
  ]);
  expect(realms[0].realm).not.toBe(realms[1].realm);

  const only = await kasumi.bidi.send("script.getRealms", { context: other });
  expect(only.realms).toEqual([realms[1]]);
  expect((await kasumi.bidi.send("script.getRealms", { type: "worker" })).realms).toEqual([]);
  const error = await kasumi.bidi.send("script.getRealms", { context: "nope" }).catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("a realm can be the target, and is the realm of the result", async () => {
  const { realms } = await kasumi.bidi.send("script.getRealms", { context });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression: "document.title = 'by realm'; document.title",
    target: { realm: realms[0].realm },
    awaitPromise: false,
  });
  expect(result).toMatchObject({ realm: realms[0].realm, result: string("by realm") });
  expect((await evaluate("document.title")).realm).toBe(realms[0].realm);

  const error = await kasumi.bidi
    .send("script.evaluate", { expression: "1", target: { realm: "nope" }, awaitPromise: false })
    .catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("a navigation gives the context a new realm, where old handles and nodes are unknown", async () => {
  const before = (await kasumi.bidi.send("script.getRealms", { context })).realms[0].realm;
  const { result: object } = await evaluate("({})", { resultOwnership: "root" });
  const { result: body } = await evaluate("document.body");
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: "about:blank",
    wait: "complete",
  });

  const after = (await kasumi.bidi.send("script.getRealms", { context })).realms[0].realm;
  expect(after).not.toBe(before);
  expect((await call("(o) => o", [{ handle: object.handle }]).catch((e) => e)).code).toBe(
    "no such handle",
  );
  expect((await call("(n) => n", [{ sharedId: body.sharedId }]).catch((e) => e)).code).toBe(
    "no such node",
  );
});
