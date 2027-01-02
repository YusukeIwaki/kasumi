// Many targets of observers in one document: a library that observes every
// link, as the prefetching of a framework does. Each check looks the box of
// every target up, so a lookup must not go over the whole layout (#261).

import { expect, test } from "bun:test";
import { waitFor } from "../support/actions";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

// Loads the page with `count` entries, scrolls it and changes it, and says
// what the observers were told and what each check of them took.
async function observe(count: number, fixed: boolean) {
  const server = await serveFixture("js-observe-many");
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    const url = `${server.origin}/?count=${count}${fixed ? "" : "&fixed=0"}`;
    await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
    const evaluate = async (expression: string) =>
      (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
    // "layout lookups <lookups> steps <rectangles and nodes gone over>", once for each check.
    const checks = () =>
      app.stderrLines()
        .map((line) => /^layout lookups (\d+) steps (\d+)$/.exec(line))
        .filter((match) => match !== null)
        .map((match) => ({ lookups: Number(match[1]), steps: Number(match[2]) }));
    const state = async () => JSON.parse(await evaluate("state()"));
    // The state once the observers have been told `entries` entries in all.
    const told = (entries: number) =>
      waitFor(async () => {
        const now = await state();
        return now.entries >= entries ? now : undefined;
      });
    const rects = (ids: string[]) =>
      evaluate(`JSON.stringify(${JSON.stringify(ids)}.map((id) => {
        const element = document.getElementById(id);
        const rect = element.getBoundingClientRect();
        return [rect.x, rect.y, rect.width, rect.height, element.getClientRects().length];
      }))`).then(JSON.parse);
    const ids = ["card-0", "link-0", `card-${count - 1}`, `link-${count - 1}`, ...(fixed ? ["bar", "top"] : [])];

    // Every target is reported once when it is first observed.
    const targets = count * 2 + (fixed ? 1 : 0);
    const loaded = await told(targets);
    const before = await rects(ids);
    const first = checks().length;

    // Scrolled to the end: the first entries leave the viewport, the last come into it.
    await evaluate("scrollTo(0, document.documentElement.scrollHeight)");
    const scrolled = await waitFor(async () => {
      const now = await state();
      return now.seen.includes(`link-${count - 1}`) ? now : undefined;
    });
    const after = await rects(ids);
    const second = checks().length;

    // A change of the document has the targets looked at again, in a new layout.
    await evaluate(`document.getElementById("card-${count - 1}").style.height = "100px"`);
    const resized = await waitFor(async () => {
      const now = await state();
      return now.sizes > count ? now : undefined;
    });
    const scrollY = await evaluate("scrollY");
    return { loaded, scrolled, resized, before, after, scrollY, checks: checks(), first, second };
  } finally {
    await app.close();
    await server.stop();
  }
}

const COUNTS = [100, 200, 400];

test("a check of the observers takes work in proportion to the number of targets", async () => {
  for (const fixed of [true, false]) {
    const runs = await Promise.all(COUNTS.map((count) => observe(count, fixed)));
    for (const [index, run] of runs.entries()) {
      const count = COUNTS[index]!;
      // When the page has loaded, after it is scrolled, and after it changes.
      expect(run.checks.length).toBeGreaterThanOrEqual(3);
      expect(run.first).toBeGreaterThanOrEqual(1);
      expect(run.second).toBeGreaterThan(run.first);
      for (const check of run.checks) {
        // A link, a card and its size are looked up, a few times each.
        expect(check.lookups).toBeGreaterThanOrEqual(count * 3);
        expect(check.lookups).toBeLessThanOrEqual(count * 20);
        // A new layout is gone over once, for all of the lookups: some
        // fifty rectangles and nodes an entry here. It was 20,000 an entry
        // with 100 entries and 80,000 with 400.
        expect(check.steps).toBeLessThanOrEqual(count * 80);
      }
      // Scrolling does not change the layout: only the words of the links are gone over.
      for (const check of run.checks.slice(run.first, run.second)) {
        expect(check.steps).toBeLessThanOrEqual(count * 10);
      }
    }
    const most = (run: (typeof runs)[number]) => Math.max(...run.checks.map((check) => check.steps));
    expect(most(runs[2]!)).toBeLessThanOrEqual(most(runs[0]!) * 4.5);
  }
}, 30000);

test("the boxes of many targets are reported where they are, before and after scrolling", async () => {
  for (const fixed of [true, false]) {
    const count = 100;
    const run = await observe(count, fixed);
    const last = count - 1;
    // Each link and each card is reported once at first, and each card's size.
    expect(run.loaded.entries).toBe(count * 2 + (fixed ? 1 : 0));
    expect(run.loaded.sizes).toBe(count);
    expect(run.loaded.seen).toContain("card-0");
    expect(run.loaded.seen).toContain("link-0");
    expect(run.loaded.seen).not.toContain(`link-${last}`);
    expect(run.scrolled.seen).toContain(`card-${last}`);
    expect(run.scrolled.seen).toContain(`link-${last}`);
    expect(run.scrolled.seen).not.toContain("card-0");
    expect(run.scrolled.seen).not.toContain("link-0");
    // One more size, of the card that a script made taller.
    expect(run.resized.sizes).toBe(count + 1);

    expect(run.scrollY).toBeGreaterThan(1000);
    const [card, link, lastCard, lastLink, bar, top] = run.before;
    // A card is a block 60px tall under the heading, 70px from the next; its link is one
    // line box inside it.
    expect(card).toEqual([10, 80, 1260, 60, 1]);
    expect(link[4]).toBe(1);
    expect(link[0]).toBeGreaterThan(card[0]);
    expect(link[1]).toBeGreaterThan(card[1]);
    expect(link[1] + link[3]).toBeLessThan(card[1] + card[3]);
    expect(lastCard).toEqual([10, 80 + 70 * last, 1260, 60, 1]);
    expect(lastLink[1] - lastCard[1]).toBe(link[1] - card[1]);
    // What scrolls with the document has moved up by as much as it was scrolled.
    for (const [index, rect] of run.before.slice(0, 4).entries()) {
      const [x, y, width, height, boxes] = rect;
      expect(run.after[index]).toEqual([x, y - run.scrollY, width, height, boxes]);
    }
    if (fixed) {
      // The fixed bar and the link in it stay where they are in the viewport.
      expect(bar).toEqual([0, 0, 1280, 30, 1]);
      expect(run.after[4]).toEqual(bar);
      expect(run.after[5]).toEqual(top);
      expect(run.loaded.seen).toContain("top");
      expect(run.scrolled.seen).toContain("top");
    }
  }
}, 30000);
