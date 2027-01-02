// Media playback is out of scope (docs/features.md). The methods that would
// control it exist and say so: they throw NotSupportedError where they are
// called, instead of being undefined or pretending that something plays.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";

let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterAll(async () => {
  await kasumi.close();
});

async function evaluate(expression: string): Promise<unknown> {
  const { result } = await kasumi.bidi.send("script.evaluate", {
    expression: `JSON.stringify(${expression})`,
    target: { context },
    awaitPromise: false,
  });
  return JSON.parse(result.value);
}

for (const tag of ["video", "audio"]) {
  test(`play(), pause() and load() of a ${tag} element throw NotSupportedError`, async () => {
    const thrown = await evaluate(`["play", "pause", "load"].map((method) => {
      const element = document.createElement("${tag}");
      try {
        element[method]();
        return "returned";
      } catch (error) {
        return [error instanceof DOMException, error.name, error.message];
      }
    })`);
    expect(thrown).toEqual(
      ["play", "pause", "load"].map((method) => [
        true,
        "NotSupportedError",
        `Failed to execute '${method}' on 'HTMLMediaElement': kasumi does not implement media playback.`,
      ]),
    );
  });
}

test("video and audio elements have interfaces of their own", async () => {
  expect(
    await evaluate(`[
      String(document.createElement("video")),
      String(document.createElement("audio")),
      document.createElement("video") instanceof HTMLVideoElement,
      document.createElement("audio") instanceof HTMLAudioElement,
      document.createElement("video") instanceof HTMLElement,
    ]`),
  ).toEqual(["[object HTMLVideoElement]", "[object HTMLAudioElement]", true, true, true]);
});
