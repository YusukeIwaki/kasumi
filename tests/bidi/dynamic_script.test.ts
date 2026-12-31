// External scripts that run when they arrive: the ones a script inserts, and
// the `async` ones of the parser. What is expected is what Chromium does
// with the same pages (HTML §4.12.1.1).

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("script-dynamic");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (path: string, wait = "complete") =>
  kasumi.bidi.send("browsingContext.navigate", { context, url: server.origin + path, wait });

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

test("inserted scripts run in the order they arrive, with a load event each", async () => {
  await navigate("/insert.html");
  // The insertion does not wait: the script goes on first.
  expect(await evaluate("order.join()")).toBe("after the insertions,fast:true,slow:true");
  expect(await evaluate("events.join()")).toBe("load /chunk.js,error /broken.js,load /chunk.js,window load:3");
});

test("the load event of the window waits for inserted scripts", async () => {
  await navigate("/insert.html", "interactive");
  expect(await evaluate("events.some((event) => event.startsWith('window load'))")).toBe(false);
  await Bun.sleep(400);
  expect(await evaluate("events.at(-1)")).toBe("window load:3");
});

test("async scripts run when they arrive; DOMContentLoaded does not wait for them", async () => {
  await navigate("/async.html");
  expect(await evaluate("order.join()")).toBe("inline,fast:true,deferred:true,slow:true");
  expect(await evaluate("events[0].startsWith('DOMContentLoaded:inline,')")).toBe(true);
  expect(await evaluate("events[0].includes('slow')")).toBe(false);
  expect(await evaluate("events.at(-1)")).toBe("load:inline,fast:true,deferred:true,slow:true");
});

test("a script inserted after the page has loaded runs too", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    script.src = "/chunk.js?name=late&delay=20";
    script.onload = () => resolve([window.order.join(), document.currentScript === null].join(" "));
    script.onerror = () => resolve("error");
    document.body.appendChild(script);
  })`);
  expect(outcome).toBe("late:true true");
});

test("the address can be given after the script is in the document, and only runs once", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    document.body.appendChild(script);
    script.onload = () => setTimeout(() => resolve(window.order.join()), 100);
    script.src = "/chunk.js?name=once";
    script.src = "/chunk.js?name=twice";
    document.body.appendChild(script);
  })`);
  expect(outcome).toBe("once:false");
});

test("a script that cannot be fetched gets an error event and does not run", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    script.src = "/broken.js";
    script.onload = () => resolve("load");
    script.onerror = (event) => resolve([event.type, event.target === script, window.order === undefined].join());
    document.head.appendChild(script);
  })`);
  expect(outcome).toBe("error,true,true");
});

test("scripts that are not classic scripts, or are not in the document, are not fetched", async () => {
  await navigate("/");
  await evaluate(`(() => {
    const data = document.createElement("script");
    data.type = "application/json";
    data.src = "/chunk.js?name=data";
    document.body.appendChild(data);
    const detached = document.createElement("script");
    detached.src = "/chunk.js?name=detached";
    document.createElement("div").appendChild(detached);
  })()`);
  await Bun.sleep(150);
  expect(await evaluate("String(window.order)")).toBe("undefined");
});

test("inserted style sheets apply when they arrive, with a load or error event each", async () => {
  await navigate("/styles.html");
  await evaluate("again");
  expect((await evaluate("events.join('|')")).split("|")).toEqual([
    "after the insertions []",
    "load fast [fast]",
    "error /broken.css",
    "load slow [slow,fast]",
    // The load event of the window waited for all three.
    "window load:4",
    "inserted again",
    "load fast again [slow,fast]",
  ]);
});
