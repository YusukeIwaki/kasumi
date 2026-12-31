// The engine never waits for the network: a slow server delays only the
// context that talks to it, and events are sent when they happen.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { load, requests } from "../../fixtures/http-basics/server";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("http-basics");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
let other: string;
beforeEach(async () => {
  requests.length = 0;
  load.peak = 0;
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  ({ context: other } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (path: string, wait = "complete", target = context) =>
  kasumi.bidi.send("browsingContext.navigate", {
    context: target,
    url: server.origin + path,
    wait,
  });

async function evaluate(expression: string, target = context) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: false,
  });
  return result.result.value;
}

const eventNames = () => kasumi.bidi.events.map((event) => event.method.split(".")[1]);

/** Resolves with whether the promise is still pending. */
const isPending = (promise: Promise<unknown>) =>
  Promise.race([promise.then(() => false), Promise.resolve(true)]);

test("a command to another context is answered while a context navigates", async () => {
  const navigation = navigate("/slow?ms=400");
  expect(await evaluate("6 * 7", other)).toBe(42);
  expect(await isPending(navigation)).toBe(true);
  await navigation;
});

test("timers of another context run while a context navigates", async () => {
  await evaluate("globalThis.late = -1; 0", other);
  const navigation = navigate("/slow?ms=400");
  await evaluate(
    "{ const set = Date.now(); setTimeout(() => (late = Date.now() - set), 20); } 0",
    other,
  );
  await navigation;
  const late = await evaluate("late", other);
  expect(late).toBeGreaterThanOrEqual(20);
  expect(late).toBeLessThan(300);
});

test("two contexts load from a slow server at the same time", async () => {
  const started = performance.now();
  await Promise.all([navigate("/slow?ms=300"), navigate("/slow?ms=300", "complete", other)]);
  expect(performance.now() - started).toBeLessThan(550);
  expect(load.peak).toBe(2);
});

test("load arrives on its own, after the command was answered", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const { navigation } = await navigate("/slow?ms=200", "none");
  expect(eventNames()).toEqual(["navigationStarted"]);

  // No further command is sent: the event has to come by itself.
  const loaded = await kasumi.bidi.waitForEvent("browsingContext.load");
  expect(loaded.params).toMatchObject({ context, navigation, url: `${server.origin}/slow?ms=200` });
  expect(eventNames()).toEqual(["navigationStarted", "navigationCommitted", "domContentLoaded", "load"]);
});

test('wait "interactive" answers at domContentLoaded, before the style sheets are in', async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  await navigate("/slow-style?ms=200", "interactive");
  expect(eventNames()).toEqual(["navigationStarted", "navigationCommitted", "domContentLoaded"]);
  expect(await evaluate("document.readyState")).toBe("interactive");

  await kasumi.bidi.waitForEvent("browsingContext.load");
  expect(await evaluate("document.readyState")).toBe("complete");
});

test("the accessibility tree waits for style sheets that are on their way", async () => {
  await navigate("/slow-style?ms=200", "interactive");
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  // The style sheet hides the heading.
  expect(JSON.stringify(root)).not.toContain("heading");
});

test("the parser waits for a script, and the rest of the engine does not", async () => {
  const navigation = navigate("/blocking-script?ms=300");
  await Bun.sleep(100);
  expect(await evaluate("document.title")).toBe("Blocked");
  expect(await evaluate("document.querySelectorAll('p').length")).toBe(0);
  expect(await evaluate("1 + 1", other)).toBe(2);

  await navigation;
  expect(await evaluate("document.title")).toBe("Blocked!");
  expect(await evaluate("document.querySelector('p').textContent")).toBe("After the script.");
});

test("deferred scripts are fetched at the same time and run in document order", async () => {
  const started = performance.now();
  await navigate("/slow-scripts?count=4&ms=200");
  expect(performance.now() - started).toBeLessThan(600);
  expect(await evaluate("document.title")).toBe("0123");
});

test("at most 6 requests go to one host at a time", async () => {
  await navigate("/slow-scripts?count=9&ms=100");
  expect(await evaluate("document.title")).toBe("012345678");
  expect(load.peak).toBe(6);
});

test("requests to the same host reuse the connection", async () => {
  await navigate("/length");
  await navigate("/chunked");
  await navigate("/missing");
  expect(new Set(requests.map((request) => request.port)).size).toBe(1);
});

test("a connection the server closes is not reused", async () => {
  await navigate("/close");
  await navigate("/length");
  expect(requests[1]!.port).not.toBe(requests[0]!.port);
});

test("a new navigation aborts the one under way", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const first = navigate("/slow?ms=400").catch((error) => error);
  const started = await kasumi.bidi.waitForEvent("browsingContext.navigationStarted");
  const second = await navigate("/length");

  expect((await first).code).toBe("unknown error");
  const aborted = await kasumi.bidi.waitForEvent("browsingContext.navigationAborted");
  expect(aborted.params.navigation).toBe(started.params.navigation);
  expect(second.navigation).not.toBe(started.params.navigation);
  expect(await evaluate("document.title")).toBe("Content-Length");
});

test("closing a context ends its navigation", async () => {
  const navigation = navigate("/slow?ms=400").catch((error) => error);
  await kasumi.bidi.send("browsingContext.close", { context });
  expect((await navigation).code).toBe("unknown error");
  expect(await evaluate("1 + 1", other)).toBe(2);
});

test("a navigation that fails is reported while other commands go on", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const error = await kasumi.bidi
    .send("browsingContext.navigate", { context, url: "http://127.0.0.1:1/", wait: "none" })
    .then(() => kasumi.bidi.waitForEvent("browsingContext.navigationFailed"));
  expect(error.params.url).toBe("http://127.0.0.1:1/");
  expect(await evaluate("location.href")).toBe("about:blank");
});
