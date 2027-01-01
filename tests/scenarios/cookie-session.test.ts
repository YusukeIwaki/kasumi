// "Sign in, look around, and stay signed in": a session kept by a cookie.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { received } from "../../fixtures/cookie-session/server";
import { click, clickAndWaitForLoad, locateByRole } from "../support/actions";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture("cookie-session");
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext.load"] });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

const navigate = (path: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url: server.origin + path, wait: "complete" });
const evaluate = async (expression: string) =>
  (await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false })).result.value;
const path = () => evaluate("location.pathname");

/** Clicks the field and types the text, key by key. */
async function type(field: Json, text: string) {
  await click(kasumi.bidi, context, field);
  const keys = [...text].flatMap((key) => [
    { type: "keyDown", value: key },
    { type: "keyUp", value: key },
  ]);
  await kasumi.bidi.send("input.performActions", { context, actions: [{ type: "key", id: "keys", actions: keys }] });
}

async function signIn(user: string, password: string) {
  const { bidi } = kasumi;
  const [name] = await locateByRole(bidi, context, "textbox", { name: "User name" });
  const [secret] = await locateByRole(bidi, context, "textbox", { name: "Password" });
  await type(name!, user);
  await type(secret!, password);
  const [button] = await locateByRole(bidi, context, "button", { name: "Sign in" });
  await clickAndWaitForLoad(bidi, context, button!);
}

test("without a session the account leads to the sign-in page", async () => {
  await navigate("/account");
  expect(await path()).toBe("/login");
});

test("a wrong password does not sign in", async () => {
  await signIn("mika", "coffee");
  expect(await path()).toBe("/login");
  expect(await locateByRole(kasumi.bidi, context, "alert")).toHaveLength(1);
  expect((await kasumi.bidi.send("storage.getCookies", {})).cookies).toEqual([]);
});

test("signing in sets the session cookie and shows the account", async () => {
  await signIn("mika", "tea-time");
  expect(await path()).toBe("/account");
  expect(await evaluate("document.querySelector('strong').textContent")).toBe("mika");

  const { cookies } = await kasumi.bidi.send("storage.getCookies", { filter: { name: "session" } });
  expect(cookies).toHaveLength(1);
  expect(cookies[0]).toMatchObject({ domain: "127.0.0.1", path: "/", httpOnly: true, sameSite: "lax" });
  // The cookie is not for scripts to see.
  expect(await evaluate("document.cookie")).toBe("");
});

test("the session lasts: over a link, a navigation, a reload and going back", async () => {
  const { bidi } = kasumi;
  const [orders] = await locateByRole(bidi, context, "link", { name: "Orders" });
  await clickAndWaitForLoad(bidi, context, orders!);
  expect(await evaluate("document.querySelector('h1').textContent")).toBe("Orders of mika");

  await navigate("/");
  expect(await path()).toBe("/account");

  await bidi.send("browsingContext.reload", { context, wait: "complete" });
  expect(await path()).toBe("/account");

  const loads = bidi.events.length;
  await bidi.send("browsingContext.traverseHistory", { context, delta: -1 });
  while (bidi.events.length === loads) await Bun.sleep(10);
  expect(await evaluate("document.querySelector('h1').textContent")).toBe("Orders of mika");
});

test("another context of the same browser is signed in too", async () => {
  const other = (await kasumi.bidi.send("browsingContext.create", { type: "tab" })).context;
  await kasumi.bidi.send("browsingContext.navigate", { context: other, url: `${server.origin}/account`, wait: "complete" });
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree", {});
  const shown = contexts.find((info: Json) => info.context === other);
  expect(shown.url).toBe(`${server.origin}/account`);
  await kasumi.bidi.send("browsingContext.close", { context: other });
});

test("a fresh browser can restore the login and origin storage", async () => {
  const { cookies } = await kasumi.bidi.send("storage.getCookies", {});
  await evaluate('localStorage.setItem("view", "orders")');
  const items = await evaluate("JSON.stringify(Object.entries(localStorage))");
  const fresh = await launchWithSession();
  try {
    const { bidi } = fresh;
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    expect((await bidi.send("storage.getCookies", {})).cookies).toEqual([]);
    for (const cookie of cookies) await bidi.send("storage.setCookie", { cookie });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/account", wait: "complete" });
    const run = async (expression: string) =>
      (await bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false })).result.value;
    expect(await run("document.querySelector('strong').textContent")).toBe("mika");
    expect(await run("document.cookie")).toBe("");
    await run(`for (const [key, value] of ${items}) localStorage.setItem(key, value)`);
    await bidi.send("browsingContext.reload", { context, wait: "complete" });
    expect(await run("localStorage.view")).toBe("orders");
  } finally {
    await fresh.close();
  }
});

test("signing out ends the session", async () => {
  await navigate("/account");
  const [button] = await locateByRole(kasumi.bidi, context, "button", { name: "Sign out" });
  await clickAndWaitForLoad(kasumi.bidi, context, button!);
  expect(await path()).toBe("/login");
  expect((await kasumi.bidi.send("storage.getCookies", {})).cookies).toEqual([]);

  await navigate("/account");
  expect(await path()).toBe("/login");
});

test("every request for a page of the session carried the cookie", () => {
  const pages = received.filter((request) => ["/account", "/orders"].includes(request.target) && request.cookie !== "");
  expect(pages.length).toBeGreaterThan(4);
  expect(new Set(pages.map((request) => request.cookie)).size).toBe(1);
});
