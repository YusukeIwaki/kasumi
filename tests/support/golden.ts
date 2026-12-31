// Assertions that compare a kasumi browsing context with a Chromium golden.
// On a mismatch the actual output is written next to the golden as
// <page>.actual.a11y.txt / <page>.actual.png / <page>.actual.snapshot.yml.

import { expect } from "bun:test";
import { type AXNode, format } from "./a11y";
import type { BidiClient } from "./bidi";
import { goldenPath } from "./fixture";
import { DEFAULT_THRESHOLD, compareImages } from "./image";

/**
 * `adjust` rewrites the golden text before comparing, for states that differ
 * from the captured one in a known way (e.g. focus after a click).
 */
export async function expectA11yToMatchGolden(
  bidi: BidiClient,
  context: string,
  fixture: string,
  page: string,
  adjust: (golden: string) => string = (golden) => golden,
): Promise<void> {
  const { root } = await bidi.send("kasumi:accessibility.getTree", { context });
  const actual = format(root as AXNode);
  const path = goldenPath(fixture, page, "a11y.txt");
  const golden = adjust(await Bun.file(path).text());
  if (actual !== golden) await Bun.write(path.replace(".a11y.txt", ".actual.a11y.txt"), actual);
  expect(actual).toBe(golden);
}

/** The snapshot for agents, against what Playwright took of the page in Chromium. */
export async function expectSnapshotToMatchGolden(
  bidi: BidiClient,
  context: string,
  fixture: string,
  page: string,
): Promise<void> {
  const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
  const actual = `${snapshot}\n`;
  const path = goldenPath(fixture, page, "snapshot.yml");
  const golden = await Bun.file(path).text();
  if (actual !== golden) await Bun.write(path.replace(".snapshot.yml", ".actual.snapshot.yml"), actual);
  expect(actual).toBe(golden);
}

export async function expectScreenshotToMatchGolden(
  bidi: BidiClient,
  context: string,
  fixture: string,
  page: string,
  threshold: number = DEFAULT_THRESHOLD,
): Promise<void> {
  const { data } = await bidi.send("browsingContext.captureScreenshot", { context });
  const actual = Buffer.from(data, "base64");
  const path = goldenPath(fixture, page, "png");
  const diff = compareImages(actual, await Bun.file(path).bytes());
  if (diff.error || diff.score > threshold) {
    await Bun.write(path.replace(".png", ".actual.png"), actual);
  }
  expect(diff.error).toBeUndefined();
  expect(diff.score).toBeLessThanOrEqual(threshold);
}
