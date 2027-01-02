import { afterEach, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

let kasumi: Kasumi;
beforeEach(async () => {
  kasumi = await launchWithSession();
});
afterEach(() => kasumi.close());

test("a new browser has no browsing contexts", async () => {
  expect(await kasumi.bidi.send("browsingContext.getTree")).toEqual({ contexts: [] });
});

test("browsingContext.create adds a top-level context at about:blank", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  const tree = await kasumi.bidi.send("browsingContext.getTree");
  expect(tree.contexts).toHaveLength(1);
  expect(tree.contexts[0]).toMatchObject({
    context,
    url: "about:blank",
    parent: null,
    children: [],
    userContext: "default",
  });
});

test("browsingContext.create rejects an invalid type", async () => {
  const error = await kasumi.bidi.send("browsingContext.create", { type: "popup" }).catch((e) => e);
  expect(error.code).toBe("invalid argument");
});

test("browsingContext.close removes the context", async () => {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.close", { context });
  expect(await kasumi.bidi.send("browsingContext.getTree")).toEqual({ contexts: [] });
});

test("browsingContext.close of an unknown context fails with no such frame", async () => {
  const error = await kasumi.bidi
    .send("browsingContext.close", { context: "nope" })
    .catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("subscribed clients receive contextCreated and contextDestroyed", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  const created = await kasumi.bidi.waitForEvent("browsingContext.contextCreated");
  expect(created.params).toMatchObject({ context, url: "about:blank" });

  await kasumi.bidi.send("browsingContext.close", { context });
  const destroyed = await kasumi.bidi.waitForEvent("browsingContext.contextDestroyed");
  expect(destroyed.params.context).toBe(context);
});

test("no events are sent without a subscription", async () => {
  await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.getTree");
  expect(kasumi.bidi.events).toEqual([]);
});

test("session.unsubscribe stops events", async () => {
  const { subscription } = await kasumi.bidi.send("session.subscribe", {
    events: ["browsingContext.contextCreated"],
  });
  await kasumi.bidi.send("session.unsubscribe", { subscriptions: [subscription] });
  await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.getTree");
  expect(kasumi.bidi.events).toEqual([]);
});

test("session.subscribe rejects unknown events", async () => {
  const error = await kasumi.bidi
    .send("session.subscribe", { events: ["foo.bar"] })
    .catch((e) => e);
  expect(error.code).toBe("invalid argument");
});

test("browsingContext.getTree with a root returns only that context", async () => {
  const first = (await kasumi.bidi.send("browsingContext.create", { type: "tab" })).context;
  const second = (await kasumi.bidi.send("browsingContext.create", { type: "tab" })).context;
  const tree = await kasumi.bidi.send("browsingContext.getTree", { root: second });
  expect(tree.contexts).toHaveLength(1);
  expect(tree.contexts[0]).toMatchObject({ context: second, parent: null, children: [] });
  expect((await kasumi.bidi.send("browsingContext.getTree", { root: first })).contexts[0].context).toBe(first);
});

test("browsingContext.getTree rejects a root that does not exist and parameters of the wrong type", async () => {
  await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  const fails = (params: Record<string, unknown>) =>
    kasumi.bidi.send("browsingContext.getTree", params).catch((error) => error.code);
  expect(await fails({ root: "no-such-context" })).toBe("no such frame");
  expect(await fails({ root: 5 })).toBe("invalid argument");
  expect(await fails({ root: null })).toBe("invalid argument");
  expect(await fails({ maxDepth: -1 })).toBe("invalid argument");
  expect(await fails({ maxDepth: 1.5 })).toBe("invalid argument");
  expect(await fails({ maxDepth: "1" })).toBe("invalid argument");
});

test("browsingContext.getTree with maxDepth 0 does not tell the children", async () => {
  await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree", { maxDepth: 0 });
  expect(contexts.map((context: { children: unknown }) => context.children)).toEqual([null, null]);
});

test("each load precedes its navigate response on a subscribed connection", async () => {
  const { bidi } = kasumi;
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("session.subscribe", { events: ["browsingContext.load"] });
  const server = await serveFixture("http-basics");
  try {
    for (let id = 100; id < 108; id++) {
      const url = server.origin + "/length?i=" + id;
      const response = await bidi.sendRaw(JSON.stringify({
        id, method: "browsingContext.navigate", params: { context, url, wait: "complete" },
      }));
      expect(response).toMatchObject({ id, type: "success" });
      expect(bidi.events).toHaveLength(id - 99);
      expect(bidi.events.at(-1)).toMatchObject({
        method: "browsingContext.load", params: { context, url, navigation: response.result.navigation },
      });
    }
  } finally {
    await server.stop();
  }
});

test("fetch interfaces are available in each fresh tab and keep their identity", async () => {
  const { bidi } = kasumi;
  for (let i = 0; i < 2; i++) {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    const { result } = await bidi.send("script.evaluate", {
      target: { context }, awaitPromise: false,
      expression: `(() => {
        if (!("Headers" in window) || Object.keys(window).includes("Headers")) return false;
        const NativeEvent = Event;
        window.Event = class {};
        const controller = new AbortController();
        let aborted = false;
        controller.signal.onabort = event => { aborted = event instanceof NativeEvent; };
        controller.abort();
        if (!aborted) return false;
        const H = Headers;
        if (H.marker || H !== Headers || !(new Response().headers instanceof H)) return false;
        H.marker = true;
        return typeof fetch === "function" && Object.getOwnPropertyNames(window).includes("Request");
      })()`,
    });
    expect(result.value).toBe(true);
  }
});
