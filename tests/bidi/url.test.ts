// URL parsing and relative URL resolution, compared with what Chromium does.
// The expectations are recorded by `bun tools/url-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { BidiError } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type UrlExpectations, UrlProbe } from "../support/url_probe";
import chromium from "./url.chromium.json";
import { NAVIGATE, REFERENCES, SCRIPT } from "./url.cases";

const expected = chromium as UrlExpectations;

let kasumi: Kasumi;
let probe: UrlProbe;
let actual: Omit<UrlExpectations, "chromium">;
beforeAll(async () => {
  kasumi = await launchWithSession();
  probe = new UrlProbe(async (method, params) => {
    try {
      return await kasumi.bidi.send(method, params);
    } catch (error) {
      if (error instanceof BidiError) throw Object.assign(error, { code: error.code });
      throw error;
    }
  });
  actual = await probe.run();
});
afterAll(async () => {
  probe.stop();
  await kasumi.close();
});

test("the recorded expectations cover every case", () => {
  expect(expected.navigate.map((outcome) => outcome.input)).toEqual(NAVIGATE);
  expect(expected.references.map((outcome) => outcome.reference)).toEqual(REFERENCES);
  expect(expected.script.map((outcome) => outcome.expression)).toEqual(SCRIPT);
});

test.each(NAVIGATE.map((input, index) => [JSON.stringify(input), index] as const))(
  "navigate to %s does what Chromium does",
  (_, index) => {
    expect(actual.navigate[index]).toEqual(expected.navigate[index]!);
  },
);

test.each(REFERENCES.map((reference, index) => [JSON.stringify(reference), index] as const))(
  "script src=%s requests what Chromium requests",
  (_, index) => {
    expect(actual.references[index]).toEqual(expected.references[index]!);
  },
);

test.each(SCRIPT.map((expression, index) => [expression, index] as const))(
  "%s gives what Chromium gives",
  (_, index) => {
    expect(actual.script[index]).toEqual(expected.script[index]!);
  },
);
