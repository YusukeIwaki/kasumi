import { afterEach, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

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

// awaitPromise. What Chromium answers was recorded with it over BiDi.

function evaluateAwaiting(expression: string, target: string = context) {
  return kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: true,
  });
}

test.each([
  ["Promise.resolve(42)", { type: "number", value: 42 }],
  ["new Promise((resolve) => setTimeout(() => resolve('late'), 50))", { type: "string", value: "late" }],
  ["Promise.resolve(Promise.resolve({ a: 1 }))", { type: "object", value: [["a", { type: "number", value: 1 }]] }],
  // Not a promise: there is nothing to wait for.
  ["7", { type: "number", value: 7 }],
  // Anything with a then method is waited for.
  ["({ then(resolve) { resolve(5); } })", { type: "number", value: 5 }],
])("with awaitPromise, script.evaluate(%p) answers with what the promise is fulfilled with", async (expression, expected) => {
  const result = await evaluateAwaiting(expression);
  expect(result.type).toBe("success");
  expect(result.result).toEqual(expected);
});

test("without awaitPromise, a promise is the result", async () => {
  expect((await evaluate("Promise.resolve(1)")).result).toEqual({ type: "promise" });
});

test.each([
  ["Promise.reject(new TypeError('nope'))", "TypeError: nope", { type: "error" }],
  ["Promise.reject('plain')", "plain", { type: "string", value: "plain" }],
  ["(() => { throw new RangeError('sync'); })()", "RangeError: sync", { type: "error" }],
])("with awaitPromise, script.evaluate(%p) answers with an exception", async (expression, text, exception) => {
  const result = await evaluateAwaiting(expression);
  expect(result.type).toBe("exception");
  expect(result.exceptionDetails.text).toBe(text);
  expect(result.exceptionDetails.exception).toEqual(exception);
});

test("script.callFunction waits for the promise of an async function", async () => {
  const call = (functionDeclaration: string) =>
    kasumi.bidi.send("script.callFunction", {
      functionDeclaration,
      arguments: [{ type: "number", value: 21 }],
      target: { context },
      awaitPromise: true,
    });
  const doubled = await call("async (a) => { await null; return a * 2; }");
  expect(doubled.result).toEqual({ type: "number", value: 42 });

  const thrown = await call("async () => { throw new Error('boom'); }");
  expect(thrown.type).toBe("exception");
  expect(thrown.exceptionDetails.text).toBe("Error: boom");
});

test("other commands are answered while a promise is awaited", async () => {
  const awaited = evaluateAwaiting("new Promise((resolve) => (globalThis.release = resolve))");
  // The second command settles the promise the first one waits for.
  expect((await evaluate("release('released'); 1 + 1")).result).toEqual({ type: "number", value: 2 });
  expect((await awaited).result).toEqual({ type: "string", value: "released" });
});

test("several commands can wait at once, and are answered as their promises settle", async () => {
  const order: string[] = [];
  const wait = (ms: number) =>
    evaluateAwaiting(`new Promise((resolve) => setTimeout(() => resolve(${ms}), ${ms}))`).then(
      (result) => order.push(`${result.result.value} ms`),
    );
  await Promise.all([wait(120), wait(20), wait(70)]);
  expect(order).toEqual(["20 ms", "70 ms", "120 ms"]);
});

test("a navigation ends the wait for a promise of the old document", async () => {
  const awaited = evaluateAwaiting("new Promise(() => {})");
  awaited.catch(() => {});
  await evaluate("0");
  await kasumi.bidi.send("browsingContext.navigate", { context, url: "about:blank", wait: "complete" });
  await expect(awaited).rejects.toMatchObject({ code: "unknown error" });
});

test("closing the context ends the wait for a promise", async () => {
  const awaited = evaluateAwaiting("new Promise(() => {})");
  awaited.catch(() => {});
  await evaluate("0");
  await kasumi.bidi.send("browsingContext.close", { context });
  await expect(awaited).rejects.toMatchObject({ code: "no such frame" });
});

test("script error stacks locate external, inline and deferred frames", async () => {
  const server = await serveFixture("script-dynamic");
  try {
    await kasumi.bidi.send("browsingContext.navigate", {
      context,
      url: server.origin + "/stack.html",
      wait: "complete",
    });
    for (const [name, frame] of [
      ["externalStack", "externalFrame@/stack.js:2"],
      ["inlineStack", "inlineFrame@/stack.html:7"],
      ["deferredStack", "deferredFrame@/deferred.js:2"],
    ] as const) {
      const stack = (await evaluate(name)).result.value;
      expect(stack.split("\n")[0]).toStartWith(frame.replace("@", "@" + server.origin) + ":");
      expect(stack.split("\n")[0]).toMatch(/:[1-9]\d*$/);
    }
  } finally {
    await server.stop();
  }
});

test("MessageChannel queues cloned messages until start and supports replies", async () => {
  const result = await kasumi.bidi.send("script.evaluate", {
    target: { context },
    awaitPromise: true,
    expression: `new Promise(resolve => {
      const { port1, port2 } = new MessageChannel();
      const log = [];
      const data = { value: 1 };
      port1.postMessage(data);
      data.value = 2;
      port1.postMessage(data);
      port2.addEventListener("message", event => {
        log.push(event.data.value, event.target === port2, event instanceof MessageEvent, event.isTrusted);
        if (event.data.value === 1) queueMicrotask(() => log.push("microtask"));
        else port2.postMessage("reply");
      });
      port1.onmessage = event => {
        port1.close();
        port2.close();
        resolve([...log, event.data].join(","));
      };
      setTimeout(() => { log.push("start"); port2.start(); }, 10);
    })`,
  });
  expect(result.result.value).toBe("start,1,true,true,true,microtask,2,true,true,true,reply");
});

test("named properties follow the connected tree and stay in their own realm", async () => {
  const other = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await evaluate('document.body.innerHTML = \'<div><form name="payment"></form></div>\'');
  expect((await evaluate("payment.tagName")).result.value).toBe("FORM");
  expect((await evaluate("'payment' in window", other.context)).result.value).toBe(false);
  await evaluate("window.container = payment.parentNode; container.remove()");
  expect((await evaluate("'payment' in window")).result.value).toBe(false);
  await evaluate("document.body.append(container)");
  expect((await evaluate("payment.tagName")).result.value).toBe("FORM");
  expect((await evaluate("({}).payment")).result.type).toBe("undefined");
});

test("autofocus skips hidden and disabled controls and respects prior focus", async () => {
  const server = await serveFixture("agent-snapshot");
  try {
    for (const [path, expected] of [["/autofocus.html", "ready"], ["/autofocus.html?focus", "prior"]]) {
      await kasumi.bidi.send("browsingContext.navigate", {
        context, url: server.origin + path, wait: "complete",
      });
      expect((await evaluate("document.activeElement.id")).result.value).toBe(expected);
    }
  } finally {
    await server.stop();
  }
});

// Recorded in Chromium. The parser pauses for the second script, then resumes.
test("MutationObserver sees parser additions before the next script and at EOF", async () => {
  const server = await serveFixture("js-dom");
  try {
    await kasumi.bidi.send("browsingContext.navigate", {
      context, url: server.origin + "/parser-observer.html", wait: "complete",
    });
    expect((await evaluate("before")).result.value).toBe(8);
    expect(JSON.parse((await evaluate("JSON.stringify(seen)")).result.value)).toEqual([
      ["HTML", "BODY", "HEAD", null],
      ["BODY", "MAIN", null, null],
      ["MAIN", "B", null, null],
      ["B", "#text", null, null],
      ["MAIN", "I", "B", null],
      ["I", "#text", null, null],
      ["BODY", "SCRIPT", "MAIN", null],
      ["SCRIPT", "#text", null, null],
      ["BODY", "FOOTER", "SCRIPT", null],
      ["FOOTER", "#text", null, null],
    ]);
  } finally {
    await server.stop();
  }
});
