// HTTP redirects on the way to a document. What Chromium answers and which
// events it sends were recorded with it over BiDi. Redirects of fetch are in
// fetch.cases.ts; what the page looks like after them is the golden of the
// nav-redirect fixture.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("nav-redirect");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  kasumi.bidi.events.length = 0;
});
afterEach(() => kasumi.close());

const navigate = (path: string) =>
  kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: server.origin + path,
    wait: "complete",
  });

/** The navigation events so far, as "name path". */
const events = () =>
  kasumi.bidi.events
    .filter((event) => event.method.startsWith("browsingContext.navigation") || /oad/.test(event.method))
    .map((event) => `${event.method.split(".")[1]} ${event.params.url.replace(server.origin, "")}`);

async function currentUrl(): Promise<string> {
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree", { root: context });
  return contexts[0].url.replace(server.origin, "");
}

test("a navigation ends where the redirects lead", async () => {
  const result = await navigate("/start");

  expect(result.url).toBe(`${server.origin}/landing.html`);
  expect(await currentUrl()).toBe("/landing.html");
  // The navigation starts at the URL that was asked for.
  expect(events()[0]).toBe("navigationStarted /start");
  expect(events().at(-1)).toBe("load /landing.html");
});

test("a redirect keeps the fragment of the URL that was asked for", async () => {
  const result = await navigate("/start#target");

  expect(result.url).toBe(`${server.origin}/landing.html#target`);
  expect(await currentUrl()).toBe("/landing.html#target");
});

test("redirects without end fail the navigation", async () => {
  await expect(navigate("/loop")).rejects.toMatchObject({ code: "unknown error" });

  expect(events()).toEqual(["navigationStarted /loop", "navigationFailed /loop"]);
  expect(await currentUrl()).toBe("about:blank");
});

test("a redirect to something that is not http fails the navigation", async () => {
  await expect(navigate("/elsewhere")).rejects.toMatchObject({ code: "unknown error" });

  expect(events()).toEqual(["navigationStarted /elsewhere", "navigationFailed /elsewhere"]);
});

const lifecycle = (path: string) =>
  ["navigationStarted", "navigationCommitted", "domContentLoaded", "load"].map(name => name + " " + path);

test("meta refresh navigates after load to a quoted relative URL", async () => {
  await navigate("/refresh.html");
  for (let i = 0; i < 100 && events().at(-1) !== "load /landing.html"; i++) await Bun.sleep(10);
  expect(events()).toEqual([...lifecycle("/refresh.html"), ...lifecycle("/landing.html")]);
});

test("meta refresh without a URL reloads after the delay", async () => {
  await navigate("/reload.html");
  const count = () => events().filter(s => s === "load /reload.html").length;
  await Bun.sleep(250);
  expect(count()).toBe(1);
  for (let i = 0; i < 150 && count() < 2; i++) await Bun.sleep(10);
  expect(events()).toEqual([...lifecycle("/reload.html"), ...lifecycle("/reload.html")]);
});
