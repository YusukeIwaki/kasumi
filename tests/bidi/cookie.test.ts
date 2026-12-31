// Cookies and the Sec-Fetch-* headers, compared with what Chromium does. The
// expectations are recorded by `bun tools/cookie-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type CookieExpectations, type CookieOutcome, CookieProbe, RULES } from "../support/cookie_probe";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import chromium from "./cookie.chromium.json";

const expected = chromium as CookieExpectations;
const names = CookieProbe.names();

let kasumi: Kasumi;
let probe: CookieProbe;
let actual: CookieOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession({ acceptInsecureCerts: true }, { KASUMI_RESOLVE: RULES.kasumi });
  probe = await CookieProbe.start((method, params) => kasumi.bidi.send(method, params));
  actual = await probe.run();
}, 180_000);
afterAll(async () => {
  await probe.stop();
  await kasumi.close();
});

test("the recorded expectations cover every case", () => {
  expect(expected.cases.map((outcome) => outcome.name)).toEqual(names);
});

test.each(names.map((name, index) => [name, index] as const))("%s", (_, index) => {
  expect(actual[index]).toEqual(expected.cases[index]!);
});
