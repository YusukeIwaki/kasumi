// After a change to the document that leaves every box where it is, the
// layout of before is kept (#241, second stage): a change to a node that is
// not in the document or has no box, an attribute the layout does not read,
// a change of colors. The trace says which (`style layout kept damage=...`,
// or `style layout us=... passes=n` with the boxes that were laid out), and
// with KASUMI_LAYOUT_CHECK every kept layout is compared with a layout of
// the document as it is.
//
// After a change that does move boxes, the boxes the change is not in are
// taken from the layout before (`style layout us=... passes=n ... records=m`:
// the boxes that were laid out, and what is kept for the next layout). Each
// such layout is compared likewise, colors included.

import { expect } from "bun:test";
import type { Kasumi } from "../support/kasumi";
import { serveFixture } from "../support/server";
import { launchTraced, traceTest } from "../support/trace";

const CHECKS = { KASUMI_STYLE_CHECK: "stderr", KASUMI_LAYOUT_CHECK: "stderr" };

/** What the layout did since `from` lines of the trace. */
function layouts(app: Kasumi, from = 0) {
  const lines = app.stderrLines().slice(from);
  const made = lines.filter((line) => line.startsWith("style layout us="));
  return {
    /** How many boxes each layout laid out. */
    boxes: made.map((line) => Number(/ passes=(\d+) /.exec(line)![1])),
    /** How many of them could take boxes from the layout before. */
    again: made.filter((line) => line.includes(" records=")).length,
    /** Why each layout that was kept could be. */
    kept: lines.filter((line) => line.startsWith("style layout kept ")).map((line) => line.split("damage=")[1]),
    checks: lines.filter((line) => line.startsWith("layout check ")),
  };
}

async function open(path: string) {
  const server = await serveFixture("css-dom-changes");
  const app = await launchTraced("on", CHECKS);
  const { bidi } = app;
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("browsingContext.navigate", { context, url: `${server.origin}${path}`, wait: "complete" });
  const evaluate = async (expression: string) =>
    (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
  let steps = 0;
  // Runs a script that changes the document and reads boxes, and says what
  // the layout did for it.
  const step = async (script: string) => {
    const from = app.stderrLines().length;
    const mark = `step ${++steps} done`;
    const value = JSON.parse(await evaluate(`JSON.stringify((() => { ${script} })(), console.error("${mark}"))`));
    await app.waitForStderr(new RegExp(`${mark}$`));
    return { value, ...layouts(app, from) };
  };
  const close = async () => {
    await step("return 0");
    // Every layout that was kept is what laying the document out gives.
    const { kept, again, checks } = layouts(app);
    expect(checks.filter((line) => line !== "layout check same")).toEqual([]);
    expect(checks).toHaveLength(kept.length + again);
    const styles = app.stderrLines().filter((line) => line.startsWith("style check "));
    expect(styles.filter((line) => line !== "style check same")).toEqual([]);
    await app.close();
    await server.stop();
  };
  return { app, bidi, context, evaluate, step, close };
}

const box = (selector: string) =>
  `(({ x, y, width, height }) => [x, y, width, height])(document.querySelector("${selector}").getBoundingClientRect())`;

// Changes that leave every box where it is, each followed by a read of a box.
const KEPT: Record<string, [script: string, damage: string]> = {
  // An attribute no rule and no box depends on.
  attribute: [`document.querySelector("#list-3-1 .label").setAttribute("data-seen", "1");`, "None"],
  // A class that turns the title of the next card red.
  color: [`document.getElementById("card-3").classList.add("open");`, "Paint"],
  // A tree that is made, and not put into the document.
  detached: [
    `const made = document.createElement("div"); made.className = "list"; made.append(makeRow(), makeRow());
     made.firstChild.firstChild.textContent = "Not shown"; made.firstChild.remove();`,
    "None",
  ],
  // Elements and texts where nothing has a box.
  head: [
    `const meta = document.createElement("meta"); meta.setAttribute("content", "1"); document.head.append(meta);
     document.title = "Another title";`,
    "None",
  ],
  // A comment among boxes.
  comment: [`document.getElementById("list-3-0").prepend(document.createComment("here"));`, "None"],
  // Nothing at all.
  nothing: [``, "None"],
};

// Changes that move boxes, or may.
const LAID_OUT: Record<string, string> = {
  text: `document.querySelector("#list-3-1 .label").firstChild.data = "Renamed to something longer";`,
  append: `document.getElementById("list-3-0").append(makeRow());`,
  remove: `document.getElementById("list-3-0").lastChild.remove();`,
  // `.tag:empty` takes the box away.
  empty: `document.querySelector("#list-3-1 .tag").firstChild.remove();`,
  // An attribute a box may be made from.
  width: `document.querySelector("#list-3-1 .label").setAttribute("width", "10");`,
  // What a pseudo-element generates.
  generated: `document.head.append(Object.assign(document.createElement("style"), { textContent: ".title::after { content: '!' }" }));`,
};

traceTest("a change that moves no box keeps the layout", async () => {
  const page = await open("/?cards=100");
  try {
    const whole = (await page.step(`return ${box("body")}`)).boxes;
    expect(whole).toHaveLength(1);
    expect(whole[0]).toBeGreaterThan(1900);
    const read = `return [${box("#card-4 .title")}, ${box("#list-3-1 .label")}, ${box("#list-3-0")}, ${box("body")}];`;
    let before = (await page.step(read)).value;
    for (const [name, [script, damage]] of Object.entries(KEPT)) {
      const step = await page.step(`${script} ${read}`);
      expect([name, step.boxes, step.kept]).toEqual([name, [], name === "nothing" ? [] : [damage]]);
      expect([name, step.value]).toEqual([name, before]);
    }
    for (const [name, script] of Object.entries(LAID_OUT)) {
      const step = await page.step(`${script} ${read}`);
      expect([name, step.boxes.length, step.kept]).toEqual([name, 1, []]);
      // The second layout of the document is made from nothing, and kept:
      // the ones after it lay out the boxes around the change, and take
      // the other cards as they are.
      if (name === "text") expect(step.boxes[0]).toBeGreaterThan(1900);
      // (The rule for `::after` changes the title of each of the 100 cards.)
      else expect([name, step.boxes[0]! < (name === "generated" ? 300 : 40)]).toEqual([name, true]);
      if (["text", "append", "empty"].includes(name)) expect([name, step.value]).not.toEqual([name, before]);
      before = step.value;
    }
    // A select is as wide as the texts of its options, shown or not.
    await page.step(`const select = document.createElement("select"); select.id = "pick";
      const option = document.createElement("option"); option.textContent = "One";
      option.setAttribute("style", "display: none"); select.append(option);
      document.querySelector(".side").append(select); return 0;`);
    const narrow = (await page.step(`return ${box("#pick")}`)).value;
    const wider = await page.step(
      `document.querySelector("#pick option").firstChild.data = "A much longer option"; return ${box("#pick")}`,
    );
    expect([wider.boxes.length, wider.kept]).toEqual([1, []]);
    expect(wider.value[2]).toBeGreaterThan(narrow[2]);
    // The color that changed is what a script is told.
    const color = await page.step(`return getComputedStyle(document.querySelector("#card-4 .title")).color`);
    expect(color.value).toBe("rgb(170, 0, 0)");
  } finally {
    await page.close();
  }
});

// Changes picked at random, with the pointer moving in between, and a box
// read after each: whenever the layout is kept, it is the layout of the
// document as it is then.
for (const query of ["", "?plain"]) {
  traceTest(`layouts kept over mixed changes are the same as new ones ${query}`, async () => {
    const page = await open(`/mixed.html${query}`);
    try {
      for (let round = 0; round < 40; round++) {
        await page.evaluate(`for (let i = 0; i < 8; i++) {
          mutate(${round * 8} + i + 1, 1 + i % 3, 1);
          document.getElementById("pool").getBoundingClientRect();
        }`);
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
      const { kept, boxes } = layouts(page.app);
      // Some of the changes are to what has no box, or to colors.
      expect(kept.length).toBeGreaterThan(20);
      expect(boxes.length).toBeGreaterThan(100);
    } finally {
      await page.close();
    }
  }, 60000);
}

// Rules that scripts add to the style sheets go the same way (#241): a rule
// that only colors leaves the layout as it is, a rule that moves boxes does
// not, wherever in the sheets the rule is put.
traceTest("a rule added to the style sheets keeps the layout only if it moves no box", async () => {
  const page = await open("/?cards=30");
  try {
    const title = box("#card-3 .title");
    const before = (await page.step(`return [${title}, ${box("#card-4")}];`)).value as number[][];

    const colored = await page.step(`const sheet = document.styleSheets[0];
      sheet.insertRule("#card-3 .title { color: rgb(1, 2, 3); }", sheet.cssRules.length);
      return [${title}, ${box("#card-4")}];`);
    expect(colored.value).toEqual(before);
    expect([colored.kept, colored.boxes]).toEqual([["Paint"], []]);

    // At the end of the sheet: the title is taller, and the card with it.
    const padded = await page.step(`const sheet = document.styleSheets[0];
      sheet.insertRule("#card-3 .title { padding-top: 20px; }", sheet.cssRules.length);
      return [${title}, ${box("#card-3")}];`);
    const [paddedTitle] = padded.value as number[][];
    expect(paddedTitle![3]).toBe(before[0]![3]! + 20);
    expect([padded.kept, padded.boxes.length]).toEqual([[], 1]);

    // Among the rules of the sheet, which gives the engine the whole text.
    const widened = await page.step(`const sheet = document.styleSheets[0];
      sheet.insertRule("#card-4 { width: 300px; }", 3); return ${box("#card-4")};`);
    expect((widened.value as number[])[2]).toBe(before[1]![2]! + 60);
    expect([widened.kept, widened.boxes.length]).toEqual([[], 1]);

    // In a `style` element of its own: the rows of a list get a box less.
    const hidden = await page.step(`const style = document.createElement("style");
      style.textContent = "#list-5-0 .tag { display: none; }"; document.head.append(style);
      return document.querySelector("#list-5-0 .tag").getBoundingClientRect().width;`);
    expect(hidden.value).toBe(0);
    expect([hidden.kept, hidden.boxes.length]).toEqual([[], 1]);

    // A rule for a pseudo-element that has a box.
    const generated = await page.step(`const sheet = document.styleSheets[0];
      sheet.insertRule('#card-6 .title::after { content: " and more"; }', sheet.cssRules.length);
      return ${box("#card-6 .title")};`);
    expect([generated.kept, generated.boxes.length]).toEqual([[], 1]);

    // A rule that matches nothing.
    const unused = await page.step(`const sheet = document.styleSheets[0];
      sheet.insertRule(".nothing-has-this { width: 1px; }", 0); return ${title};`);
    expect([unused.kept, unused.boxes]).toEqual([["None"], []]);
  } finally {
    await page.close();
  }
});
