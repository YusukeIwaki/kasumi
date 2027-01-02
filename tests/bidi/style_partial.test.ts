// After a change to the document, only the elements the change can reach are
// computed again (#241): the changed element and its subtree, the siblings
// and ancestors that selectors make depend on it. The trace says how many
// (`style partial ... restyled=n`), and with KASUMI_STYLE_CHECK every such
// update is compared with a computation of the whole document.

import { expect } from "bun:test";
import { serveFixture } from "../support/server";
import { launchTraced, traceTest } from "../support/trace";

interface Step {
  /** What the script read after the change. */
  value: unknown;
  /** How many elements each update of the styles computed again. */
  restyled: number[];
  /** How many times the whole document was computed. */
  whole: number;
}

// Loads the page with `cards` cards and gives a function that runs a script
// that changes the document and reads from the layout, and says what the
// styles did for it.
async function open(cards: number) {
  const server = await serveFixture("css-dom-changes");
  const app = await launchTraced("on", { KASUMI_STYLE_CHECK: "stderr" });
  const { bidi } = app;
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?cards=${cards}`, wait: "complete" });
  const evaluate = async (expression: string) =>
    (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
  const lines = (prefix: string) => app.stderrLines().filter((line) => line.startsWith(prefix));
  // The check computes the whole document too, once for each update.
  const counts = () =>
    [lines("style partial ").length, lines("style compute ").length - lines("style check ").length] as const;
  let steps = 0;
  const step = async (script: string): Promise<Step> => {
    const [partial, whole] = counts();
    // The mark comes after everything the script had the engine say.
    const mark = `step ${++steps} done`;
    const value = JSON.parse(await evaluate(`JSON.stringify((() => { ${script} })(), console.error("${mark}"))`));
    await app.waitForStderr(new RegExp(`${mark}$`));
    const restyled = lines("style partial ")
      .slice(partial)
      .map((line) => Number(/ restyled=(\d+) /.exec(line)![1]));
    return { value, restyled, whole: counts()[1] - whole };
  };
  // The styles and the layout of the document as loaded.
  const elements = await evaluate("document.body.getBoundingClientRect(), document.querySelectorAll('*').length");
  await step("return 0");
  const close = async () => {
    // Every update was compared with the whole computation, and was the same.
    await step("return 0");
    const checks = lines("style check ");
    expect(checks.filter((line) => line !== "style check same")).toEqual([]);
    expect(checks).toHaveLength(lines("style partial ").length);
    await app.close();
    await server.stop();
  };
  return { step, elements, close };
}

const sum = (numbers: number[]) => numbers.reduce((total, n) => total + n, 0);
const color = (selector: string, property = "color") =>
  `getComputedStyle(document.querySelector("${selector}")).${property}`;

// The changes a script makes, each followed by a read of what it changed.
const CHANGES: Record<string, string> = {
  // A row at the end of a list: the row, and the rows of the list (`+`, `:nth-child()`).
  append: `const list = document.getElementById("list-3-0"); list.append(makeRow());
    return [list.children.length, ${color("#list-3-0 > .row:last-child", "backgroundColor")}, list.getBoundingClientRect().height];`,
  // A row at the start: every row of the list is at another position.
  prepend: `const list = document.getElementById("list-3-0"); list.prepend(makeRow());
    return [...list.children].map((row) => [getComputedStyle(row).backgroundColor, getComputedStyle(row.firstChild).fontWeight]);`,
  // An attribute nothing looks at, on a leaf.
  attribute: `const label = document.querySelector("#list-3-1 .label"); label.setAttribute("data-seen", "1");
    return label.getBoundingClientRect().width > 0;`,
  // The text of a leaf.
  text: `const label = document.querySelector("#list-3-1 .label"); label.firstChild.data = "Renamed";
    return [label.textContent, label.getBoundingClientRect().width > 0];`,
  remove: `const list = document.getElementById("list-3-0"); list.firstChild.remove();
    return [...list.children].map((row) => [getComputedStyle(row).backgroundColor, getComputedStyle(row.firstChild).fontWeight]);`,
  // A class that the title of the next card depends on (`.card.open + .card .title`).
  open: `document.getElementById("card-3").classList.add("open");
    return [${color("#card-3 .title")}, ${color("#card-4 .title")}, ${color("#card-5 .title")}];`,
  // An element `:has()` of an ancestor asks for.
  flag: `const flag = document.createElement("i"); flag.className = "flag"; document.querySelector("#card-3 .title").append(flag);
    return [${color("#panel-0", "borderLeftColor")}, ${color("#panel-1", "borderLeftColor")}];`,
  unflag: `document.querySelector(".flag").remove(); return ${color("#panel-0", "borderLeftColor")};`,
  // `:has()` left of a descendant combinator: the subtree of its element.
  entry: `const flag = document.createElement("i"); flag.className = "flag"; document.getElementById("side").append(flag);
    return [${color("#entry")}, ${color("#card-3 .title")}];`,
  // `:empty`: the last child of an element goes.
  empty: `const tag = document.querySelector("#list-3-1 .tag"); tag.firstChild.remove();
    return [getComputedStyle(tag).display, tag.getBoundingClientRect().width];`,
  // `:has()` takes the box of a panel away: the titles in it, which are not
  // computed again, lose what their `::after` generates.
  gone: `const gone = document.createElement("i"); gone.className = "gone"; document.querySelector("#card-25 .title").append(gone);
    return [document.getElementById("panel-2").getBoundingClientRect().height, document.getElementById("card-25").getBoundingClientRect().height];`,
  // Ten rows at once.
  many: `const list = document.getElementById("list-5-0"); for (let i = 0; i < 10; i++) list.append(makeRow());
    return [list.children.length, list.getBoundingClientRect().height > 0];`,
};

async function run(cards: number) {
  const page = await open(cards);
  try {
    const steps: Record<string, Step> = {};
    for (const [name, script] of Object.entries(CHANGES)) {
      steps[name] = await page.step(script);
    }
    return { elements: page.elements as number, steps };
  } finally {
    await page.close();
  }
}

traceTest("a change to the document recomputes the styles of what it can reach", async () => {
  const { elements, steps } = await run(100);
  expect(elements).toBeGreaterThan(1900);
  const restyled = (name: string) => sum(steps[name]!.restyled);
  // Nothing made the whole document be computed again.
  expect(Object.values(steps).map((step) => step.whole)).toEqual(Object.keys(CHANGES).map(() => 0));

  // The new row (3 elements) and the two rows before it, with their
  // descendants: `.row:first-child .label` looks at the siblings of a row
  // from below. The panel, for `:has()`.
  expect(steps.append!.value).toEqual([3, "rgb(228, 228, 228)", expect.any(Number)]);
  expect(restyled("append")).toBe(3 + 6 + 1);
  // The stripes and the bold first label move with the rows.
  const [odd, even] = ["rgb(228, 228, 228)", "rgba(0, 0, 0, 0)"];
  expect(steps.prepend!.value).toEqual([[odd, "700"], [even, "400"], [odd, "400"], [even, "400"]]);
  expect(restyled("prepend")).toBe(3 + 9 + 1);
  // The label, the tag after it (`+`), and the panel, which asks what is
  // in it (`:has()`).
  expect(restyled("attribute")).toBe(2 + 1);
  expect(steps.text!.value).toEqual(["Renamed", true]);
  expect(restyled("text")).toBe(0);
  expect(steps.remove!.value).toEqual([[odd, "700"], [even, "400"], [odd, "400"]]);
  expect(restyled("remove")).toBe(9 + 1);
  // The card, and the cards after it in its panel with their subtrees:
  // not the other panels, and not the cards before it.
  const [dark, red] = ["rgb(34, 34, 34)", "rgb(170, 0, 0)"];
  expect(steps.open!.value).toEqual([dark, red, dark]);
  expect(restyled("open")).toBe(7 * 19 + 3 + 1);
  // The panel that has the flag, not the one that has none. Its style is
  // another one, so its ten cards are asked what they inherit: nothing new,
  // and it ends there.
  expect(steps.flag!.value).toEqual(["rgb(204, 0, 0)", "rgb(204, 204, 204)"]);
  expect(restyled("flag")).toBe(1 + 1 + 10);
  expect(steps.unflag!.value).toBe("rgb(204, 204, 204)");
  expect(restyled("unflag")).toBe(1 + 10);
  // The group with its entries and the flag, and nothing of the cards.
  expect(steps.entry!.value).toEqual(["rgb(204, 0, 0)", dark]);
  expect(restyled("entry")).toBe(4);
  // The tag, and the panel that may have it.
  expect(steps.empty!.value).toEqual(["none", 0]);
  expect(restyled("empty")).toBe(1 + 1);
  expect(steps.gone!.value).toEqual([0, 0]);
  expect(restyled("gone")).toBe(1 + 1 + 10);
  // Ten rows, the two that were there, and the panel: the work grows with
  // the change.
  expect(restyled("many")).toBe(10 * 3 + 2 * 3 + 1);
});

traceTest("how much is recomputed does not depend on the size of the document", async () => {
  const small = await run(30);
  const large = await run(100);
  expect(large.elements).toBeGreaterThan(small.elements * 3);
  for (const name of Object.keys(CHANGES)) {
    expect([name, large.steps[name]!.restyled]).toEqual([name, small.steps[name]!.restyled]);
    expect([name, large.steps[name]!.value]).toEqual([name, small.steps[name]!.value]);
  }
});

// Changes picked at random, in a document whose rules have every kind of
// selector that makes an element depend on others, with the pointer moving
// in between: each update must come to what the whole computation does.
// "?plain": the same without counters and quotes, so that the content of
// pseudo-elements is brought up to date one element at a time.
for (const query of ["", "?plain"]) {
  traceTest(`updates after mixed changes are the same as the whole computation ${query}`, async () => {
    const server = await serveFixture("css-dom-changes");
    const app = await launchTraced("on", { KASUMI_STYLE_CHECK: "stderr" });
    const { bidi } = app;
    try {
      const { context } = await bidi.send("browsingContext.create", { type: "tab" });
      const url = `${server.origin}/mixed.html${query}`;
      await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
      const evaluate = async (expression: string) =>
        (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
      for (let round = 0; round < 30; round++) {
        // Reads after every change, and after every third and ninth.
        await evaluate(`mutate(${round + 1}, 30, ${[1, 3, 9][round % 3]})`);
        const point = { x: 20 + ((round * 37) % 400), y: 5 + ((round * 53) % 300) };
        const actions = [
          { type: "pointerMove", ...point },
          ...(round % 4 === 0 ? [{ type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }] : []),
        ];
        await bidi.send("input.performActions", { context, actions: [{ type: "pointer", id: "mouse", actions }] });
        await evaluate("getComputedStyle(document.body).color");
      }
      await evaluate(`console.error("mixed done")`);
      await app.waitForStderr(/mixed done$/);
      const lines = (prefix: string) => app.stderrLines().filter((line) => line.startsWith(prefix));
      const checks = lines("style check ");
      expect(checks.filter((line) => line !== "style check same")).toEqual([]);
      expect(checks.length).toBeGreaterThan(300);
      // The walk over the whole document is only for counters and quotes.
      const walked = lines("style partial ").filter((line) => line.includes(" walked=true ")).length;
      if (query === "?plain") expect(walked).toBeLessThan(checks.length / 2);
      else expect(walked).toBeGreaterThan(checks.length / 2);
    } finally {
      await app.close();
      await server.stop();
    }
  }, 60000);
}
