import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { requests } from "../../fixtures/http-basics/server";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("http-basics");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  requests.length = 0;
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (url: string, wait?: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url, ...(wait ? { wait } : {}) });

async function currentUrl(): Promise<string> {
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree");
  return contexts[0].url;
}

test("navigate changes the URL of the context", async () => {
  const url = `${server.origin}/length`;
  const result = await navigate(url, "complete");
  expect(result.url).toBe(url);
  expect(result.navigation).toBeString();
  expect(await currentUrl()).toBe(url);
});

test("navigate sends a well-formed GET request", async () => {
  await navigate(`${server.origin}/length?q=1#section`);
  expect(requests).toHaveLength(1);
  expect(requests[0]!.target).toBe("/length?q=1");
  expect(requests[0]!.headers.host).toBe(new URL(server.origin).host);
  expect(requests[0]!.headers["user-agent"]).toStartWith("kasumi/");
  expect(await currentUrl()).toBe(`${server.origin}/length?q=1#section`);
});

test("a URL without a path requests /", async () => {
  await navigate(server.origin);
  expect(requests[0]!.target).toBe("/");
  expect(await currentUrl()).toBe(`${server.origin}/`);
});

test.each(["/length", "/chunked", "/close"])("navigate completes for %s", async (path) => {
  await navigate(server.origin + path, "complete");
  expect(await currentUrl()).toBe(server.origin + path);
});

test("navigate to a 404 page succeeds", async () => {
  await navigate(`${server.origin}/missing`);
  expect(await currentUrl()).toBe(`${server.origin}/missing`);
});

test("subscribed clients receive navigationStarted, domContentLoaded and load in order", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const url = `${server.origin}/length`;
  const before = Date.now();
  const { navigation } = await navigate(url, "complete");
  const load = await kasumi.bidi.waitForEvent("browsingContext.load");

  expect(kasumi.bidi.events.map((event) => event.method)).toEqual([
    "browsingContext.navigationStarted",
    "browsingContext.domContentLoaded",
    "browsingContext.load",
  ]);
  expect(load.params).toMatchObject({ context, navigation, url });
  expect(load.params.timestamp).toBeGreaterThanOrEqual(before);
});

test("navigate to an unreachable server fails with unknown error", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const error = await navigate("http://127.0.0.1:1/").catch((e) => e);
  expect(error.code).toBe("unknown error");
  await kasumi.bidi.waitForEvent("browsingContext.navigationFailed");
  expect(await currentUrl()).toBe("about:blank");
});

test("navigate to an unsupported scheme fails with unknown error", async () => {
  const error = await navigate("gopher://example.test/").catch((e) => e);
  expect(error.code).toBe("unknown error");
});

test("navigate in an unknown context fails with no such frame", async () => {
  const error = await kasumi.bidi
    .send("browsingContext.navigate", { context: "nope", url: server.origin })
    .catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("navigate rejects an invalid wait value", async () => {
  const error = await navigate(server.origin, "eventually").catch((e) => e);
  expect(error.code).toBe("invalid argument");
});

test("a navigation gives the context a new realm", async () => {
  const evaluate = (expression: string) =>
    kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
  await evaluate("globalThis.leftover = 1");
  await navigate(`${server.origin}/length`);
  expect((await evaluate("typeof leftover")).result.value).toBe("undefined");
});

test("navigate to about:blank succeeds without a request", async () => {
  await navigate(`${server.origin}/length`);
  requests.length = 0;
  await navigate("about:blank");
  expect(requests).toHaveLength(0);
  expect(await currentUrl()).toBe("about:blank");
});
