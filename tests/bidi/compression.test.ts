import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { largeText, requests } from "../../fixtures/http-compression/server";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("http-compression");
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

const text = () => evaluate("document.querySelector('p').textContent");

test("requests announce gzip and deflate, and nothing else", async () => {
  await navigate("/gzip");
  expect(requests[0]!.headers["accept-encoding"]).toBe("gzip, deflate");
});

test.each([
  ["/double-gzip", "Gzip twice."],
  ["/mixed-chunked", "Gzip then deflate."],
  ["/gzip", "The body is a gzip stream."],
  ["/x-gzip", "An old name for gzip."],
  ["/deflate-zlib", "The body is a zlib stream."],
  ["/deflate-raw", "The body is a bare deflate stream."],
  ["/stored", "Blocks without compression."],
  ["/fixed", "Blocks with the fixed Huffman codes."],
  ["/gzip-chunked", "The gzip stream arrives a few bytes at a time."],
])("%s is decoded", async (path, expected) => {
  await navigate(path);
  expect(await text()).toBe(expected);
});

test("a large body with many blocks and distant matches is decoded exactly", async () => {
  await navigate("/large");
  expect(await text()).toBe(largeText);
});

test("codes split across chunk boundaries are decoded exactly", async () => {
  await navigate("/large-chunked");
  expect(await text()).toBe(largeText.slice(0, 40000));
});

test("compressed scripts are decoded", async () => {
  await navigate("/with-script");
  expect(await evaluate("document.title")).toBe("set by a compressed script");
});

// The remaining tests follow what Chromium does with the same responses.

test("a stream that ends early yields what was decoded", async () => {
  await navigate("/truncated");
  const decoded = (await text()) as string;
  expect(decoded.length).toBeGreaterThan(4000);
  expect(largeText).toStartWith(decoded);
});

test.each(["/corrupt", "/not-gzip"])("navigation to %s fails", async (path) => {
  const error = await navigate(path).catch((e) => e);
  expect(error.code).toBe("unknown error");
  expect(error.message).toContain("content decoding failed");
});

test("a wrong checksum after the data is ignored", async () => {
  await navigate("/bad-checksum");
  expect(await text()).toBe("The CRC in the gzip trailer is wrong.");
});

test("a body with an unknown coding is used as it is", async () => {
  await navigate("/unknown-coding");
  expect(await text()).toBe("An unknown coding.");
});
