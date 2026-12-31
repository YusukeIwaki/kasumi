// What kasumi says it is: the User-Agent string of Chromium on the platform
// with `kasumi/<version>` at the end, and the User-Agent Client Hints.
//
// The shape of `navigator` and of the hints was recorded from Chromium; the
// brands differ by design.

import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { requests } from "../../fixtures/http-basics/server";
import { type Kasumi, launch } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const USER_AGENT =
  /^Mozilla\/5\.0 \([^)]+\) AppleWebKit\/537\.36 \(KHTML, like Gecko\) Chrome\/\d+\.0\.0\.0( Mobile)? Safari\/537\.36 kasumi\/\d+\.\d+\.\d+$/;

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
let capabilities: Record<string, unknown>;
beforeAll(async () => {
  server = await serveFixture("http-basics");
  kasumi = await launch();
  ({ capabilities } = await kasumi.bidi.send("session.new", { capabilities: {} }));
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});
beforeEach(() => {
  requests.length = 0;
});

const navigate = (url: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

test("requests carry the User-Agent of Chromium with kasumi at the end, and the low-entropy hints", async () => {
  await navigate(`${server.origin}/length`);
  const headers = requests[0]!.headers;
  expect(headers["user-agent"]).toMatch(USER_AGENT);
  const major = /Chrome\/(\d+)/.exec(headers["user-agent"]!)![1];
  expect(headers["sec-ch-ua"]).toBe(`"Chromium";v="${major}", "kasumi";v="0", "Not/A)Brand";v="8"`);
  expect(headers["sec-ch-ua-mobile"]).toBe("?0");
  expect(headers["sec-ch-ua-platform"]).toMatch(/^"(Linux|macOS)"$/);
});

test("the session and navigator report the same User-Agent as the requests", async () => {
  await navigate(`${server.origin}/length`);
  const sent = requests[0]!.headers["user-agent"];
  expect(capabilities.userAgent).toBe(sent);
  expect(await evaluate("navigator.userAgent")).toBe(sent);
  expect(await evaluate("navigator.appVersion")).toBe(sent!.slice("Mozilla/".length));
  expect(
    await evaluate(
      "[navigator.appCodeName, navigator.appName, navigator.product, navigator.productSub, navigator.vendor, navigator.vendorSub].join('|')",
    ),
  ).toBe("Mozilla|Netscape|Gecko|20030107|Google Inc.|");
  expect(await evaluate("navigator.platform")).toMatch(/^(Linux x86_64|MacIntel)$/);
});

test("navigator.userAgentData gives the brands, and more when asked", async () => {
  await navigate(`${server.origin}/length`);
  expect(await evaluate("String(navigator.userAgentData)")).toBe("[object NavigatorUAData]");
  expect(await evaluate("navigator.userAgentData instanceof NavigatorUAData")).toBe(true);
  const low = JSON.parse((await evaluate("JSON.stringify(navigator.userAgentData)")) as string);
  expect(low.brands.map((entry: { brand: string }) => entry.brand)).toEqual([
    "Chromium",
    "kasumi",
    "Not/A)Brand",
  ]);
  expect(low.mobile).toBe(false);
  expect(low.platform).toMatch(/^(Linux|macOS)$/);
  expect(await evaluate("Object.isFrozen(navigator.userAgentData.brands)")).toBe(true);
  // Without a hint that is known, only the low-entropy ones come back.
  expect(
    await evaluate(
      "navigator.userAgentData.getHighEntropyValues(['nothing']).then((values) => Object.keys(values).join())",
    ),
  ).toBe("brands,mobile,platform");
  const high = JSON.parse(
    (await evaluate(
      "navigator.userAgentData.getHighEntropyValues(['architecture', 'bitness', 'model', 'platformVersion', 'uaFullVersion', 'fullVersionList', 'wow64', 'formFactors']).then(JSON.stringify)",
    )) as string,
  );
  // The order of the keys and the values that say nothing are Chromium's.
  expect(Object.keys(high)).toEqual([
    "architecture",
    "bitness",
    "brands",
    "formFactors",
    "fullVersionList",
    "mobile",
    "model",
    "platform",
    "platformVersion",
    "uaFullVersion",
    "wow64",
  ]);
  expect(high.architecture).toMatch(/^(x86|arm)$/);
  expect([high.bitness, high.model, high.platformVersion, high.wow64, high.formFactors]).toEqual([
    "64",
    "",
    "",
    false,
    ["Desktop"],
  ]);
  expect(high.uaFullVersion).toMatch(/^\d+\.0\.0\.0$/);
  expect(high.fullVersionList[1]).toEqual({ brand: "kasumi", version: "0.0.0.0" });
  expect(await evaluate("try { new NavigatorUAData(); 'made' } catch (error) { error.name }")).toBe(
    "TypeError",
  );
});

test("a page that is not in a secure context has no userAgentData", async () => {
  await navigate("about:blank");
  expect(await evaluate("typeof navigator.userAgentData")).toBe("undefined");
  expect(await evaluate("navigator.userAgent")).toMatch(USER_AGENT);
});
