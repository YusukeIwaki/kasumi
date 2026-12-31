// localStorage and sessionStorage across documents: which documents share an
// area, how long it lasts, and the storage event. What one document sees of
// the Storage interface is in fixtures/js-dom (storage).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let kasumi: Kasumi;
let site: FixtureServer;
let other: FixtureServer;
beforeAll(async () => {
  // Two servers are two origins: the port is part of it.
  [site, other] = await Promise.all([serveFixture("hello-static"), serveFixture("hello-static")]);
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await Promise.all([site.stop(), other.stop()]);
});

async function open(url?: string): Promise<string> {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  if (url !== undefined) await kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
  return context;
}

async function evaluate(context: string, expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  return result.type === "success" ? result.result.value : result.exceptionDetails.text;
}

test("localStorage is shared by the documents of an origin, and only by them", async () => {
  const first = await open(`${site.origin}/`);
  const second = await open(`${site.origin}/?second`);
  const elsewhere = await open(`${other.origin}/`);
  await evaluate(first, `localStorage.setItem("shared", "from the first")`);
  expect(await evaluate(second, `localStorage.getItem("shared")`)).toBe("from the first");
  expect(await evaluate(elsewhere, `String(localStorage.getItem("shared"))`)).toBe("null");
  expect(await evaluate(elsewhere, `localStorage.length`)).toBe(0);

  // It outlives the document and the context.
  await kasumi.bidi.send("browsingContext.navigate", { context: first, url: `${site.origin}/?again`, wait: "complete" });
  expect(await evaluate(first, `localStorage.shared`)).toBe("from the first");
  await kasumi.bidi.send("browsingContext.close", { context: first });
  await kasumi.bidi.send("browsingContext.close", { context: second });
  expect(await evaluate(await open(`${site.origin}/`), `localStorage.getItem("shared")`)).toBe("from the first");
});

test("sessionStorage belongs to one tab, and stays with it across documents", async () => {
  const first = await open(`${site.origin}/`);
  const second = await open(`${site.origin}/`);
  await evaluate(first, `sessionStorage.setItem("mine", "first tab")`);
  expect(await evaluate(second, `String(sessionStorage.getItem("mine"))`)).toBe("null");

  await kasumi.bidi.send("browsingContext.navigate", { context: first, url: `${site.origin}/?next`, wait: "complete" });
  expect(await evaluate(first, `sessionStorage.getItem("mine")`)).toBe("first tab");
  // Another origin in the same tab has an area of its own.
  await kasumi.bidi.send("browsingContext.navigate", { context: first, url: `${other.origin}/`, wait: "complete" });
  expect(await evaluate(first, `sessionStorage.length`)).toBe(0);
  await kasumi.bidi.send("browsingContext.navigate", { context: first, url: `${site.origin}/`, wait: "complete" });
  expect(await evaluate(first, `sessionStorage.getItem("mine")`)).toBe("first tab");
});

test("the other documents of the origin get a storage event", async () => {
  const listen = `globalThis.seen = []; addEventListener("storage", (event) => seen.push(
    [event.key, event.oldValue, event.newValue, event.url, event.storageArea === localStorage ? "local" : "session"].join("|")
  )); 0`;
  const writer = await open(`${site.origin}/?writer`);
  const reader = await open(`${site.origin}/?reader`);
  const elsewhere = await open(`${other.origin}/`);
  for (const context of [writer, reader, elsewhere]) await evaluate(context, listen);
  await evaluate(writer, `localStorage.clear(); 0`);
  await evaluate(reader, `seen.length = 0`);

  const url = `${site.origin}/?writer`;
  await evaluate(writer, `localStorage.setItem("k", "1"); localStorage.setItem("k", "2"); localStorage.setItem("k", "2");
    localStorage.removeItem("k"); localStorage.removeItem("k"); localStorage.other = "x"; localStorage.clear(); localStorage.clear();
    sessionStorage.setItem("session", "not told to other tabs"); 0`);
  expect(await evaluate(reader, `seen.join("\\n")`)).toBe(
    [`k||1|${url}|local`, `k|1|2|${url}|local`, `k|2||${url}|local`, `other||x|${url}|local`, `|||${url}|local`].join("\n"),
  );
  // Not the document that made the change, and no other origin.
  expect(await evaluate(writer, `seen.length`)).toBe(0);
  expect(await evaluate(elsewhere, `seen.length`)).toBe(0);
});

test("a document without an origin of its own has no storage", async () => {
  const blank = await open();
  expect(await evaluate(blank, `try { localStorage; "allowed" } catch (error) { error.name }`)).toBe("SecurityError");
  expect(await evaluate(blank, `try { sessionStorage; "allowed" } catch (error) { error.name }`)).toBe("SecurityError");
  expect(await evaluate(blank, `typeof Storage`)).toBe("function");
});
