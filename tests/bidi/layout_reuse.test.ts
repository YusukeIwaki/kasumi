// After a change that moves boxes, the layout is made from the one before
// (#241, layout plan B): the boxes the change is not in are taken as they
// are, with all that is in them, and the boxes around the change are laid
// out again. The trace says how many were (`style layout us=... passes=n
// ... records=m`), and with KASUMI_LAYOUT_CHECK every such layout is
// compared with one made from nothing: every rectangle, in order, with its
// color.

import { expect } from "bun:test";
import { serveFixture } from "../support/server";
import { launchTraced, traceTest } from "../support/trace";

const CHECKS = { KASUMI_STYLE_CHECK: "stderr", KASUMI_LAYOUT_CHECK: "stderr" };

async function open(path: string) {
  const server = await serveFixture("css-dom-changes");
  const app = await launchTraced("on", CHECKS);
  const { bidi } = app;
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("browsingContext.navigate", { context, url: `${server.origin}${path}`, wait: "complete" });
  const evaluate = async (expression: string) =>
    (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
  let steps = 0;
  /** The layouts since `from` lines of the trace. */
  const layouts = (from = 0) => {
    const lines = app.stderrLines().slice(from);
    const made = lines.filter((line) => line.startsWith("style layout us="));
    const number = (line: string, name: string) => Number(new RegExp(` ${name}=(\\d+)`).exec(line)?.[1] ?? 0);
    return {
      /** The boxes each layout laid out, and the layouts of boxes it took. */
      boxes: made.map((line) => number(line, "passes")),
      taken: made.map((line) => number(line, "reused")),
      /** Those that could take boxes from the layout before. */
      again: made.filter((line) => line.includes(" records=")),
      checks: lines.filter((line) => line.startsWith("layout check ")),
    };
  };
  // Runs a script that changes the document and reads boxes.
  const step = async (script: string) => {
    const from = app.stderrLines().length;
    const mark = `step ${++steps} done`;
    const value = JSON.parse(await evaluate(`JSON.stringify((() => { ${script} })(), console.error("${mark}"))`));
    await app.waitForStderr(new RegExp(`${mark}$`));
    return { value, ...layouts(from) };
  };
  const close = async () => {
    await step("return 0");
    const { checks } = layouts();
    expect(checks.filter((line) => line !== "layout check same")).toEqual([]);
    const styles = app.stderrLines().filter((line) => line.startsWith("style check "));
    expect(styles.filter((line) => line !== "style check same")).toEqual([]);
    await app.close();
    await server.stop();
  };
  return { app, bidi, context, evaluate, step, layouts, close };
}

const box = (selector: string) =>
  `(({ x, y, width, height }) => [x, y, width, height])(document.querySelector("${selector}").getBoundingClientRect())`;

// Changes to one card, each followed by a read of boxes after it.
const CHANGES: Record<string, string> = {
  text: `document.querySelector("#list-3-1 .label").firstChild.data = "Renamed to something longer";`,
  append: `document.getElementById("list-3-0").append(makeRow());`,
  remove: `document.getElementById("list-3-0").lastChild.remove();`,
  padding: `document.querySelector("#card-3 .title").style.paddingTop = "14px";`,
  hidden: `document.getElementById("list-3-1").style.display = "none";`,
  shown: `document.getElementById("list-3-1").style.display = "";`,
  // Ten rows at once: the work grows with the change.
  many: `for (let i = 0; i < 10; i++) document.getElementById("list-3-0").append(makeRow());`,
  // The color of a card, which moves nothing, and then a change elsewhere:
  // the card is painted anew in the layout the second change brings.
  color: `document.getElementById("card-5").style.color = "rgb(0, 0, 200)"; ${box("body")};
    document.querySelector("#list-3-1 .label").firstChild.data = "Again";`,
};

async function run(cards: number) {
  const page = await open(`/?cards=${cards}`);
  const read = `return [${box("#card-3")}, ${box("#card-4 .title")}, ${box("#list-3-1 .label")}, ${box("body")}];`;
  const steps: Record<string, { boxes: number; value: unknown }> = {};
  try {
    const first = await page.step(read);
    // The second layout is made from nothing too, and kept.
    const second = await page.step(`document.body.append(document.createElement("div")); ${read}`);
    expect(second.boxes).toHaveLength(1);
    expect(second.boxes[0]).toBeGreaterThan(first.boxes[0]! * 0.9);
    for (const [name, script] of Object.entries(CHANGES)) {
      const { boxes, again, value } = await page.step(`${script} ${read}`);
      expect([name, boxes.length, again.length]).toEqual([name, name === "color" ? 1 : 1, 1]);
      steps[name] = { boxes: boxes[0]!, value };
    }
    return { elements: first.boxes[0]!, steps };
  } finally {
    await page.close();
  }
}

traceTest("a change lays out the boxes around it, however large the document is", async () => {
  const small = await run(30);
  const large = await run(100);
  expect(large.elements).toBeGreaterThan(small.elements * 3);
  for (const name of Object.keys(CHANGES)) {
    // The card and the boxes around it, up to the root: not the other cards.
    expect([name, large.steps[name]!.boxes < 60]).toEqual([name, true]);
    expect([name, large.steps[name]!.boxes]).toEqual([name, small.steps[name]!.boxes]);
  }
  expect(large.steps.many!.boxes).toBeGreaterThan(large.steps.append!.boxes + 10);
  // The boxes are where a layout from nothing puts them (the check), and
  // the ones below the change have moved with it.
  const [card, next] = large.steps.many!.value as number[][];
  const [, before] = large.steps.text!.value as number[][];
  expect(card![3]).toBeGreaterThan(100);
  expect(next).not.toEqual(before);
});

// A stretched item of a row is laid out twice, and only the second layout is
// placed: what is kept of the first is its size, not its boxes. When the
// other item gets shorter, the first layout is the one that is placed, and
// its boxes are made then, in the order they would have had.
traceTest("a layout that was only measured is made when it is placed after all", async () => {
  const page = await open("/boxes.html");
  try {
    await page.step(`return ${box("body")}`);
    const made = await page.step(`const stage = document.createElement("div");
      stage.innerHTML = '<div class="row" id="stretch"><div id="sa"><span class="rel bg">a</span></div>' +
        '<div id="sb" class="big"><span class="rel bg">b</span><br>b</div><div id="sc" class="qb">c</div></div>';
      document.body.prepend(stage.firstChild);
      return [${box("#sa")}, ${box("#sb")}];`);
    const [stretched, tall] = made.value as number[][];
    expect(stretched![3]).toBe(tall![3]!);
    const shorter = await page.step(`const item = document.getElementById("sb");
      item.className = "small"; item.lastChild.remove(); item.lastChild.remove();
      return [${box("#sa")}, ${box("#sb")}];`);
    const [natural, short] = shorter.value as number[][];
    expect(natural![3]).toBeLessThan(stretched![3]!);
    expect(short![3]).toBe(natural![3]!);
    expect(shorter.again).toHaveLength(1);
    expect(Number(/ solidified=(\d+) /.exec(shorter.again[0]!)![1])).toBeGreaterThan(0);
  } finally {
    await page.close();
  }
});

// The color an element has while the pointer is over it is brought up to
// date without a layout. The next layout, for a change elsewhere, paints
// the element in that color.
traceTest("a color that changed with the pointer is in the next layout", async () => {
  const page = await open("/?cards=30");
  try {
    await page.step(`return ${box("body")}`);
    await page.step(`document.getElementById("list-3-0").append(makeRow()); return ${box("body")}`);
    const [x, y] = (await page.step(`return ${box("#entry")}`)).value as number[];
    const from = page.app.stderrLines().length;
    await page.bidi.send("input.performActions", {
      context: page.context,
      actions: [{ type: "pointer", id: "mouse", actions: [{ type: "pointerMove", x: x! + 5, y: y! + 5 }] }],
    });
    const hovered = await page.step(`return getComputedStyle(document.getElementById("entry")).color`);
    expect(hovered.value).toBe("rgb(0, 0, 204)");
    // Only colors: no layout, and not even the styles of the document.
    expect(hovered.boxes).toEqual([]);
    const updates = page.app.stderrLines().slice(from).filter((line) => line.startsWith("style update "));
    expect(updates.length).toBeGreaterThan(0);
    const changed = await page.step(`document.getElementById("list-3-0").append(makeRow()); return ${box("body")}`);
    expect(changed.again).toHaveLength(1);
    expect(changed.boxes[0]).toBeLessThan(60);
  } finally {
    await page.close();
  }
});

// Changes picked at random in a document with floats, margins that collapse,
// positioned, fixed and sticky boxes, stacking, flex, grid, tables, lists,
// form controls and generated content, with a box read after each change and
// the pointer moving in between: each layout that is made from the one
// before comes to what a layout from nothing does.
for (const query of ["", "?plain"]) {
  traceTest(`layouts made from the one before are the same as new ones ${query}`, async () => {
    const page = await open(`/boxes.html${query}`);
    try {
      for (let round = 0; round < 40; round++) {
        // Reads after every change, and after every second and fifth.
        await page.evaluate(`mutate(${round + 1}, 10, ${[1, 2, 5][round % 3]})`);
        const point = { x: 20 + ((round * 37) % 400), y: 5 + ((round * 53) % 300) };
        const actions = [
          { type: "pointerMove", ...point },
          ...(round % 4 === 0 ? [{ type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] : []),
        ];
        await page.bidi.send("input.performActions", {
          context: page.context,
          actions: [{ type: "pointer", id: "mouse", actions }],
        });
        await page.evaluate(`document.body.getBoundingClientRect().height`);
      }
      await page.step("return 0");
      const { again, boxes, taken, checks } = page.layouts();
      expect(again.length).toBeGreaterThan(150);
      expect(checks.length).toBeGreaterThanOrEqual(again.length);
      // Most layouts take most of their boxes from the one before.
      const sum = (numbers: number[]) => numbers.reduce((total, n) => total + n, 0);
      expect(sum(taken)).toBeGreaterThan(again.length * 5);
      expect(sum(boxes) / boxes.length).toBeLessThan(Math.max(...boxes) / 2);
    } finally {
      await page.close();
    }
  }, 120000);
}
