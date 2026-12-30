// Character encodings other than UTF-8 are not decoded, but a page that
// declares one is reported. The pages Chromium agrees on are compared with
// goldens instead (fixtures/encoding).

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("encoding");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (path: string) =>
  kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: server.origin + path,
    wait: "complete",
  });

async function evaluate(expression: string): Promise<unknown> {
  const { result } = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  return result.value;
}

/** The encoding warnings written up to now. */
async function warnings(): Promise<string[]> {
  // Standard error is read asynchronously: wait for a line written after the navigation.
  await evaluate("console.error('end of the test')");
  await kasumi.waitForStderr(/end of the test/);
  return kasumi.stderrLines().filter((line) => line.includes("warning:"));
}

test.each([
  ["/shift-jis-header", "the Content-Type header"],
  ["/shift-jis-meta", "a meta element"],
])("a page that declares Shift_JIS in %s still loads, with a warning", async (path, source) => {
  const result = await navigate(path);
  expect(result.url).toBe(server.origin + path);

  expect(await evaluate("document.title")).toBe("Shift_JIS");
  // Read as UTF-8: the bytes that are not UTF-8 become U+FFFD.
  expect(await evaluate("document.querySelector('p').textContent")).toContain("\ufffd");
  expect(await warnings()).toEqual([
    `kasumi: warning: ${server.origin}${path}: ${source} declares the encoding shift_jis, ` +
      "which is not supported: read as UTF-8",
  ]);
});

test("a style sheet that declares Shift_JIS is used, with a warning", async () => {
  await navigate("/shift-jis-stylesheet");
  expect(await warnings()).toEqual([
    `kasumi: warning: a resource of ${server.origin}/shift-jis-stylesheet: the Content-Type ` +
      "header declares the encoding shift_jis, which is not supported: read as UTF-8",
  ]);
});

test.each([
  "/utf8-bom",
  "/bom-over-header",
  "/header-charset",
  "/header-quoted",
  "/meta-charset",
  "/meta-http-equiv",
  "/meta-after-comment",
  "/header-over-meta",
  "/stylesheet-bom",
  "/utf16-meta",
])("%s declares UTF-8: no warning", async (path) => {
  await navigate(path);
  expect(await warnings()).toEqual([]);
});

test("a byte order mark is not part of the document", async () => {
  await navigate("/utf8-bom");
  expect(await evaluate("document.documentElement.outerHTML.includes('\\ufeff')")).toBe(false);
  expect(await evaluate("document.compatMode")).toBe("CSS1Compat");
});
