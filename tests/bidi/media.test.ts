// The stubs of the media elements (docs/engine.md, "メディア要素"): nothing
// is fetched and nothing plays. What they answer is compared with a Chromium
// element that has loaded nothing, recorded by `bun tools/media-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type MediaExpectations, type MediaOutcome, runMediaCases } from "../support/media_probe";
import { CASES } from "./media.cases";
import chromium from "./media.chromium.json";

const expected = chromium as MediaExpectations;

let kasumi: Kasumi;
let actual: MediaOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession();
  actual = await runMediaCases((method, params) => kasumi.bidi.send(method, params));
}, 30_000);
afterAll(() => kasumi.close());

test("the recorded expectations cover every case", () => {
  expect(expected.cases.map((outcome) => outcome.expression)).toEqual([...CASES]);
});

test.each(CASES.map((expression, index) => [expression, index] as const))("%s gives what Chromium gives", (_, index) => {
  expect(actual[index]).toEqual(expected.cases[index]!);
});

async function evaluate(expression: string): Promise<unknown> {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  try {
    const answer = await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: true });
    if (answer.type !== "success") throw new Error(answer.exceptionDetails.text);
    return answer.result.value;
  } finally {
    await kasumi.bidi.send("browsingContext.close", { context });
  }
}

// Where kasumi differs from Chromium on purpose. The values in the comments
// are Chromium's (159).

test("play() resolves, with or without a source", async () => {
  // Chromium: the promise stays pending without a source, and is rejected
  // with NotSupportedError when the source cannot be loaded. Either stops a
  // script that awaits it.
  const result = await evaluate(`(async () => {
    const outcomes = [];
    for (const src of [null, "/missing.mp4"]) {
      const video = document.createElement("video");
      if (src) video.src = src;
      outcomes.push(await video.play().then((value) => String(value), (error) => "rejected " + error.name));
    }
    outcomes.push(await new Audio("/missing.mp3").play().then(String));
    return outcomes.join();
  })()`);
  expect(result).toBe("undefined,undefined,undefined");
});

test("nothing plays: play() and pause() change no state and fire no event", async () => {
  // Chromium: play() clears `paused` and fires play and waiting, pause()
  // fires pause, load() fires emptied, and setting the volume and the rate
  // fires volumechange and ratechange, all without a source.
  const result = await evaluate(`(async () => {
    const video = document.createElement("video");
    document.body.append(video);
    const events = [];
    for (const name of ["loadstart", "play", "playing", "waiting", "pause", "emptied", "error", "abort", "volumechange", "ratechange", "timeupdate", "seeking", "ended"]) {
      video.addEventListener(name, () => events.push(name));
    }
    const states = [video.paused];
    await video.play();
    states.push(video.paused);
    video.pause();
    video.volume = 0.5;
    video.playbackRate = 2;
    video.currentTime = 3;
    video.load();
    states.push(video.paused);
    await new Promise((resolve) => setTimeout(resolve, 50));
    return JSON.stringify([states, events]);
  })()`);
  expect(result).toBe("[[true,true,true],[]]");
});

test("canPlayType() is empty for every type", async () => {
  // Chromium: "maybe" for video/mp4, "probably" with its codecs.
  const result = await evaluate(`JSON.stringify(["video/mp4", 'video/mp4; codecs="avc1.42E01E"', "audio/mpeg", "video/webm"].map((type) => document.createElement("video").canPlayType(type)))`);
  expect(result).toBe('["","","",""]');
});

test("an element with a src stays as one that has loaded nothing, and requests nothing", async () => {
  // Chromium: networkState is NETWORK_NO_SOURCE (3) at once, and once the
  // load has failed there is an error event and `error.code` is 4.
  const result = await evaluate(`(async () => {
    const video = document.createElement("video");
    let failed = false;
    video.onerror = () => (failed = true);
    video.src = "/missing.mp4";
    document.body.append(video);
    await new Promise((resolve) => setTimeout(resolve, 50));
    return JSON.stringify([video.networkState, video.readyState, video.error, video.currentSrc, failed, performance.getEntriesByType?.("resource").length ?? 0]);
  })()`);
  expect(result).toBe('[0,0,null,"",false,0]');
});

test("muted follows the attribute until a script sets it", async () => {
  // Chromium: only the attribute the element was made with counts (false, false).
  const result = await evaluate(`(() => {
    const video = document.createElement("video");
    video.setAttribute("muted", "");
    const before = video.muted;
    video.muted = false;
    return JSON.stringify([before, video.muted]);
  })()`);
  expect(result).toBe("[true,false]");
});
