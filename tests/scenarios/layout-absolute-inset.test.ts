// "Open the list of cards and click a card: the link that covers it opens the article."

import { afterAll, beforeAll, expect, test } from "bun:test";
import { clickAndWaitForLoad } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
let kasumi: Kasumi;
beforeAll(async () => {
  server = await serveFixture("layout-absolute-inset");
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext.load"] });
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

async function open(): Promise<string> {
  const { bidi } = kasumi;
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
  return context;
}

/** [x, y, width, height] of each element with an id; those in a stage are relative to it. */
async function rects(context: string): Promise<Record<string, number[]>> {
  const { result } = await kasumi.bidi.send("script.evaluate", {
    expression: `JSON.stringify(Object.fromEntries([...document.querySelectorAll("[id]")].map((element) => {
      const rect = element.getBoundingClientRect();
      const stage = element.closest(".stage")?.getBoundingClientRect();
      const origin = stage ?? { x: 0, y: 0 };
      // Rounded: the boxes below a text are at fractions of a pixel.
      const round = (value) => Math.round(value * 100) / 100;
      return [element.id, [rect.x - origin.x, rect.y - origin.y, rect.width, rect.height].map(round)];
    })))`,
    target: { context },
    awaitPromise: false,
  });
  return JSON.parse(result.value);
}

test("a box between top and bottom is as tall as Chromium makes it", async () => {
  const all = await rects(await open());
  // What Chrome 159 reports for the boxes whose size does not depend on a font.
  expect(all).toMatchObject({
    rail: [1256, 0, 24, 1024],
    both: [10, 10, 180, 90],
    nested: [10, 90, 20, 10],
    inset: [40, 12, 120, 96],
    min: [0, 10, 50, 150],
    max: [60, 10, 50, 40],
    "max-percent": [120, 0, 50, 60],
    margin: [0, 10, 46, 90],
    "percent-height": [60, 0, 30, 60],
    given: [100, 10, 30, 20],
    "auto-margins": [140, 10, 30, 100],
    center: [70, 30, 100, 40],
    "push-down": [0, 90, 30, 30],
    column: [0, 0, 60, 120],
    last: [0, 100, 60, 20],
    image: [80, 0, 40, 30],
  });
  // The covering boxes are the padding box of what they cover, whatever its height.
  expect(all["cover-block"]).toEqual(all["card-block"]);
  expect(all["cover-column"]).toEqual(all["card-column"]);
  expect(all["card-block"]![3]).toBeGreaterThan(50);
  expect(all.backdrop).toEqual(all.scene);
  expect(all.scene).toEqual([20, all.scene![1]!, 500, 220]);
  // The dialog is in the middle of the scene.
  const [scene, dialog] = [all.scene!, all.dialog!];
  expect(dialog.slice(2)).toEqual([280, 120]);
  expect(dialog[0]! - scene[0]!).toBe(110);
  expect(dialog[1]! - scene[1]!).toBeCloseTo(50, 1);
});

for (const [card, article] of [
  ["block", "1"],
  ["column", "2"],
] as const) {
  test(`clicking the middle of the ${card} card follows the link that covers it`, async () => {
    const { bidi } = kasumi;
    const context = await open();
    const { nodes } = await bidi.send("browsingContext.locateNodes", {
      context,
      locator: { type: "css", value: `#card-${card} a[href]` },
    });
    expect(nodes).toHaveLength(1);
    await clickAndWaitForLoad(bidi, context, nodes[0]);

    const { contexts } = await bidi.send("browsingContext.getTree", { root: context });
    expect(contexts[0].url).toBe(`${server.origin}/articles/${article}/`);
  });
}

test("the page reads like it does in Chromium", async () => {
  await expectA11yToMatchGolden(kasumi.bidi, await open(), "layout-absolute-inset", "index");
});
