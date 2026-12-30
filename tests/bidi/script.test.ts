import { afterEach, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

function evaluate(expression: string, target: string = context) {
  return kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: false,
  });
}

test.each([
  ["1 + 2", { type: "number", value: 3 }],
  ["0.5", { type: "number", value: 0.5 }],
  ["-0", { type: "number", value: "-0" }],
  ["0 / 0", { type: "number", value: "NaN" }],
  ["1 / 0", { type: "number", value: "Infinity" }],
  ["'ka' + 'sumi'", { type: "string", value: "kasumi" }],
  ["'霞'", { type: "string", value: "霞" }],
  ["true", { type: "boolean", value: true }],
  ["null", { type: "null" }],
  ["undefined", { type: "undefined" }],
])("script.evaluate(%p) serializes a primitive", async (expression, expected) => {
  const result = await evaluate(expression);
  expect(result.type).toBe("success");
  expect(result.result).toEqual(expected);
});

test("script.evaluate reports a thrown exception", async () => {
  const result = await evaluate("throw new TypeError('boom')");
  expect(result.type).toBe("exception");
  expect(result.exceptionDetails.text).toBe("TypeError: boom");
});

test("globals persist within a context and are isolated between contexts", async () => {
  await evaluate("globalThis.answer = 42");
  expect((await evaluate("answer")).result).toEqual({ type: "number", value: 42 });

  const other = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  expect((await evaluate("typeof answer", other.context)).result).toEqual({
    type: "string",
    value: "undefined",
  });
});

test("script.evaluate in an unknown context fails with no such frame", async () => {
  const error = await evaluate("1", "nope").catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("script.evaluate requires awaitPromise", async () => {
  const error = await kasumi.bidi
    .send("script.evaluate", { expression: "1", target: { context } })
    .catch((e) => e);
  expect(error.code).toBe("invalid argument");
});
