// The storage module where the answer is the specification's and not
// Chromium's, which is lenient with what it does not understand. What both
// agree on is in cookie.cases.ts.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";

let kasumi: Kasumi;
beforeAll(async () => {
  kasumi = await launchWithSession();
});
afterAll(() => kasumi.close());

const code = (method: string, params: Record<string, unknown>) =>
  kasumi.bidi.send(method, params).then(
    () => "no error",
    (error) => error.code,
  );
const text = (value: string) => ({ type: "string", value });
const cookie = (fields: Record<string, unknown>) => ({
  cookie: { name: "a", value: text("1"), domain: "example.test", ...fields },
});

test("a filter with a field of the wrong type is an invalid argument", async () => {
  for (const filter of [{ name: 1 }, { sameSite: "sometimes" }, { secure: "yes" }, { size: -1 }, { value: "1" }]) {
    expect(await code("storage.getCookies", { filter })).toBe("invalid argument");
    expect(await code("storage.deleteCookies", { filter })).toBe("invalid argument");
  }
});

test("a partition that cannot be is refused", async () => {
  const unknown = { type: "storageKey", userContext: "nobody" };
  for (const command of ["storage.getCookies", "storage.deleteCookies"]) {
    expect(await code(command, { partition: unknown })).toBe("no such user context");
    expect(await code(command, { partition: { type: "elsewhere" } })).toBe("invalid argument");
    expect(await code(command, { partition: { type: "context", context: "nowhere" } })).toBe("no such frame");
  }
  expect(await code("storage.setCookie", { ...cookie({}), partition: unknown })).toBe("no such user context");
});

test("a cookie that is not well-formed is an invalid argument", async () => {
  expect(await code("storage.setCookie", { cookie: { name: "a", value: text("1") } })).toBe("invalid argument");
  expect(await code("storage.setCookie", cookie({ value: "1" }))).toBe("invalid argument");
  expect(await code("storage.setCookie", cookie({ secure: "yes" }))).toBe("invalid argument");
  expect(await code("storage.setCookie", cookie({ expiry: "soon" }))).toBe("invalid argument");
  expect(await code("storage.setCookie", {})).toBe("invalid argument");
});

test("a cookie with SameSite=None that is not Secure cannot be set", async () => {
  // Chromium answers this with success and stores nothing.
  expect(await code("storage.setCookie", cookie({ sameSite: "none" }))).toBe("unable to set cookie");
  expect((await kasumi.bidi.send("storage.getCookies", {})).cookies).toEqual([]);
});

test("what is not supported says so", async () => {
  expect(await code("storage.setCookie", cookie({ value: { type: "base64", value: "MQ==" } }))).toBe(
    "unsupported operation",
  );
  const partitioned = { type: "storageKey", sourceOrigin: "https://example.test" };
  expect(await code("storage.setCookie", { ...cookie({}), partition: partitioned })).toBe("unsupported operation");
});

test("a cookie set over BiDi can be read back, with the fields of network.Cookie", async () => {
  const expiry = Math.floor(Date.now() / 1000) + 3600;
  await kasumi.bidi.send("storage.setCookie", cookie({ path: "/x", httpOnly: true, secure: true, sameSite: "lax", expiry }));
  const { cookies, partitionKey } = await kasumi.bidi.send("storage.getCookies", { filter: { name: "a" } });
  expect(partitionKey).toEqual({ userContext: "default" });
  expect(cookies).toEqual([
    { name: "a", value: text("1"), domain: "example.test", path: "/x", size: 2, httpOnly: true, secure: true, sameSite: "lax", expiry },
  ]);
  await kasumi.bidi.send("storage.deleteCookies", {});
});
