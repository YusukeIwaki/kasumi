// iframes are child browsing contexts that are not loaded until a command
// asks for them.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { requests } from "../../fixtures/iframe-basics/server";
import type { Json } from "../support/bidi";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("iframe-basics");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  requests.length = 0;
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
});
afterEach(() => kasumi.close());

async function children(): Promise<Json[]> {
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree");
  return contexts[0].children;
}

async function evaluate(expression: string, target: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: false,
  });
  return result.result.value;
}

const eventsNamed = (name: string) =>
  kasumi.bidi.events.filter((event) => event.method === `browsingContext.${name}`);

test("opening a page does not load its iframes", async () => {
  expect(requests).toEqual(["/"]);
  await expectA11yToMatchGolden(kasumi.bidi, context, "iframe-basics", "outer");
  expect(requests).toEqual(["/"]);
});

test("getTree lists the iframes as children, with the URLs they have", async () => {
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree");
  expect(contexts).toHaveLength(1);
  expect(contexts[0]).toMatchObject({ context, parent: null, url: `${server.origin}/` });
  const frames = contexts[0].children as Json[];
  expect(frames.map((frame) => frame.url)).toEqual([
    `${server.origin}/inner.html`,
    `http://localhost:${server.port}/inner.html`,
    "about:srcdoc",
    `${server.origin}/inner.html`,
  ]);
  for (const frame of frames) {
    expect(frame).toEqual({
      context: expect.any(String),
      url: expect.any(String),
      children: [],
      originalOpener: null,
      userContext: "default",
      clientWindow: expect.any(String),
    });
  }
  expect(new Set(frames.map((frame) => frame.context)).size).toBe(4);
  // Listing them loads nothing either.
  expect(requests).toEqual(["/"]);
});

test("a child context is announced when its iframe is found", async () => {
  const created = eventsNamed("contextCreated").map((event) => event.params);
  expect(created).toHaveLength(5);
  expect(created[0]).toMatchObject({ context, parent: null });
  const frames = await children();
  expect(created.slice(1).map((info) => [info.context, info.parent, info.url])).toEqual(
    frames.map((frame) => [frame.context, context, "about:blank"]),
  );
});

test("the first command for a child context loads its document", async () => {
  const [same] = await children();
  await expectA11yToMatchGolden(kasumi.bidi, same!.context, "iframe-basics", "inner");
  // Only that one was loaded, once.
  expect(requests).toEqual(["/", "/inner.html"]);
  await kasumi.bidi.send("kasumi:accessibility.getTree", { context: same!.context });
  expect(requests).toEqual(["/", "/inner.html"]);
});

test("scripts run in the child's own document and realm", async () => {
  const [same] = await children();
  expect(await evaluate("document.title", same!.context)).toBe("Inner document");
  expect(await evaluate("location.href", same!.context)).toBe(`${server.origin}/inner.html`);
  expect(await evaluate("document.title", context)).toBe("Outer document");

  const { realms } = await kasumi.bidi.send("script.getRealms");
  expect(realms.map((realm: Json) => realm.context)).toEqual([context, same!.context]);
  expect(realms[0].realm).not.toBe(realms[1].realm);
});

test("an iframe from another origin and an inline one load the same way", async () => {
  const frames = await children();
  expect(await evaluate("location.host", frames[1]!.context)).toBe(`localhost:${server.port}`);
  expect(await evaluate("document.body.textContent", frames[2]!.context)).toBe("Written inline");
  expect(requests).toEqual(["/", "/inner.html"]);
});

test("nodes can be located and clicked inside a child context", async () => {
  const [same] = await children();
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context: same!.context,
    locator: { type: "accessibility", value: { role: "button", name: "Inner button" } },
  });
  expect(nodes).toHaveLength(1);
  await evaluate(
    "document.querySelector('button').onclick = () => (document.title = 'clicked'); 0",
    same!.context,
  );
  await kasumi.bidi.send("input.performActions", {
    context: same!.context,
    actions: [
      {
        type: "pointer",
        id: "mouse",
        actions: [
          {
            type: "pointerMove",
            x: 0,
            y: 0,
            origin: { type: "element", element: { sharedId: nodes[0].sharedId } },
          },
          { type: "pointerDown", button: 0 },
          { type: "pointerUp", button: 0 },
        ],
      },
    ],
  });
  expect(await evaluate("document.title", same!.context)).toBe("clicked");
});

test("commands for several children at once each load their own", async () => {
  const frames = await children();
  const titles = await Promise.all(
    [frames[0]!, frames[3]!].map((frame) => evaluate("document.title", frame.context)),
  );
  expect(titles).toEqual(["Inner document", "Inner document"]);
  expect(requests).toEqual(["/", "/inner.html", "/inner.html"]);
});

test("an iframe added by a script becomes a child context", async () => {
  await evaluate(
    "document.body.appendChild(document.createElement('iframe')).setAttribute('src', '/inner.html'); 0",
    context,
  );
  const frames = await children();
  expect(frames).toHaveLength(5);
  expect(await evaluate("document.title", frames[4]!.context)).toBe("Inner document");
});

test("navigating the parent away destroys its child contexts", async () => {
  const frames = await children();
  await evaluate("1", frames[0]!.context);
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/inner.html`,
    wait: "complete",
  });
  const destroyed = eventsNamed("contextDestroyed").map((event) => event.params);
  expect(destroyed.map((info) => [info.context, info.parent, info.url])).toEqual(
    frames.map((frame) => [frame.context, context, frame.url]),
  );
  expect(await children()).toEqual([]);
  const error = await evaluate("1", frames[0]!.context).catch((e) => e);
  expect(error.code).toBe("no such frame");
  const { realms } = await kasumi.bidi.send("script.getRealms");
  expect(realms).toHaveLength(1);
});

test("removing an iframe destroys its child context", async () => {
  const frames = await children();
  await evaluate("document.querySelector('iframe').remove(); 0", context);
  expect((await children()).map((frame) => frame.context)).toEqual(
    frames.slice(1).map((frame) => frame.context),
  );
  await kasumi.bidi.waitForEvent("browsingContext.contextDestroyed");
  expect(eventsNamed("contextDestroyed").map((event) => event.params.context)).toEqual([
    frames[0]!.context,
  ]);
});

test("closing the parent closes its children with it", async () => {
  const frames = await children();
  await evaluate("1", frames[0]!.context);
  await kasumi.bidi.send("browsingContext.close", { context });
  expect((await kasumi.bidi.send("browsingContext.getTree")).contexts).toEqual([]);
  const error = await evaluate("1", frames[0]!.context).catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("a child context can be navigated like any other", async () => {
  const frames = await children();
  const result = await kasumi.bidi.send("browsingContext.navigate", {
    context: frames[2]!.context,
    url: `${server.origin}/inner.html`,
    wait: "complete",
  });
  expect(result.url).toBe(`${server.origin}/inner.html`);
  expect(await evaluate("document.title", frames[2]!.context)).toBe("Inner document");
  expect((await children())[2]!.url).toBe(`${server.origin}/inner.html`);
});

test("getTree with an iframe as its root names the parent; maxDepth limits the levels", async () => {
  const [first] = await children();
  const child = first!.context as string;
  const below = await kasumi.bidi.send("browsingContext.getTree", { root: child });
  expect(below.contexts).toHaveLength(1);
  expect(below.contexts[0]).toMatchObject({ context: child, parent: context });

  const shallow = await kasumi.bidi.send("browsingContext.getTree", { root: context, maxDepth: 0 });
  expect(shallow.contexts[0]).toMatchObject({ context, parent: null, children: null });

  const one = await kasumi.bidi.send("browsingContext.getTree", { root: context, maxDepth: 1 });
  const listed = one.contexts[0].children as Json[];
  expect(listed.length).toBeGreaterThan(0);
  // The children are listed, without a parent of their own and without theirs.
  expect(listed[0]).toMatchObject({ context: child, children: null });
  expect("parent" in (listed[0] as object)).toBe(false);
});
