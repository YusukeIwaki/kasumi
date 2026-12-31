// Form submission, compared with what Chromium does. The expectations are
// recorded by `bun tools/form-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type FormExpectations, type FormOutcome, FormProbe } from "../support/form_probe";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { CASES } from "./form.cases";
import chromium from "./form.chromium.json";

const expected = chromium as FormExpectations;

let kasumi: Kasumi;
let probe: FormProbe;
let actual: FormOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession();
  probe = await FormProbe.start((method, params) => kasumi.bidi.send(method, params));
  actual = await probe.run();
}, 30_000);
afterAll(async () => {
  await probe.stop();
  await kasumi.close();
});

test("the recorded expectations cover every case", () => {
  expect(expected.cases.map((outcome) => outcome.name)).toEqual(Object.keys(CASES));
});

test.each(Object.keys(CASES).map((name, index) => [name, index] as const))("%s", (_, index) => {
  expect(actual[index]).toEqual(expected.cases[index]!);
});
