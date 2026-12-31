// fetch and the CORS protocol, compared with what Chromium does. The
// expectations are recorded by `bun tools/fetch-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";
import { type FetchExpectations, type FetchOutcome, FetchProbe } from "../support/fetch_probe";
import { CASES } from "./fetch.cases";
import chromium from "./fetch.chromium.json";

const expected = chromium as FetchExpectations;

let kasumi: Kasumi;
let probe: FetchProbe;
let actual: FetchOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession();
  probe = new FetchProbe((method, params) => kasumi.bidi.send(method, params));
  actual = await probe.run();
});
afterAll(async () => {
  probe.stop();
  await kasumi.close();
});

test("the recorded expectations cover every case", () => {
  expect(expected.cases.map((outcome) => outcome.name)).toEqual(Object.keys(CASES));
});

test.each(Object.keys(CASES).map((name, index) => [name, index] as const))("%s", (_, index) => {
  expect(actual[index]).toEqual(expected.cases[index]!);
});

// The page changes as its requests are answered, so it has no golden of its
// own: its final state is compared with a page that is in that state from the
// start (see the fixture skill).
test("a page that renders what it fetches ends up like Chromium's", async () => {
  const server = await serveFixture("fetch-json-render");
  try {
    const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
    await kasumi.bidi.send("browsingContext.navigate", {
      context,
      url: `${server.origin}/`,
      wait: "complete",
    });
    const finished = await kasumi.bidi.send("script.evaluate", {
      expression: "done",
      target: { context },
      awaitPromise: true,
    });
    expect(finished.type).toBe("success");
    await expectA11yToMatchGolden(kasumi.bidi, context, "fetch-json-render", "after");
  } finally {
    await server.stop();
  }
});
