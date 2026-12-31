// The session history (location, history, traverseHistory, reload), compared
// with what Chromium does. The expectations are
// recorded by `bun tools/history-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type HistoryExpectations, type HistoryOutcome, HistoryProbe } from "../support/history_probe";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { CASES } from "./history.cases";
import chromium from "./history.chromium.json";

const expected = chromium as HistoryExpectations;

let kasumi: Kasumi;
let probe: HistoryProbe;
let actual: HistoryOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession();
  probe = await HistoryProbe.start(
    (method, params) => kasumi.bidi.send(method, params),
    (listener) => {
      // The client keeps the events in a list: watch what is added to it.
      const events = kasumi.bidi.events;
      const push = events.push.bind(events);
      events.push = (...added) => {
        added.forEach(listener);
        return push(...added);
      };
    },
  );
  actual = await probe.run();
}, 120_000);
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
