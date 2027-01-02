// Rows of flex nested in each other: a container that is an item itself lays
// its items out each time it is laid out, so what was laid out under the same
// conditions before has to be taken from there (#238).

import { expect, test } from "bun:test";
import { waitFor } from "../support/actions";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";
import { launchTraced, traceTest } from "../support/trace";

traceTest("items of nested flex rows are laid out once for each set of conditions", async () => {
  const server = await serveFixture("layout-flex-nested");
  const app = await launchTraced();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/", wait: "complete" });
    const evaluate = async (expression: string) =>
      (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
    // Asking for a size lays the document out; the trace says how.
    const traced = () => app.stderrLines().filter((line) => line.startsWith("style layout "));
    const layout = async (after: number) => {
      const width = await evaluate(`document.querySelector("#entry-0 .tag").getBoundingClientRect().width`);
      const lines = await waitFor(async () => (traced().length > after ? traced() : undefined));
      const [, passes, reused] = lines.at(-1)!.match(/ passes=(\d+) reused=(\d+) /)!;
      return { width, passes: Number(passes), reused: Number(reused), layouts: lines.length };
    };
    const boxes = await evaluate(`document.querySelectorAll("body, body *").length`);
    expect(boxes).toBe(1146);

    // An item is measured, laid out at its width, and laid out again if it
    // is stretched, and so is what is in it: between three and four times a
    // box here, where it was more than eight before.
    const first = await layout(0);
    expect(first.passes).toBeLessThanOrEqual(boxes * 4);
    expect(first.passes).toBeGreaterThanOrEqual(boxes);
    expect(first.reused).toBeGreaterThan(boxes);

    // `:hover` widens the tag of an entry, which is laid out anew.
    const { nodes } = await bidi.send("browsingContext.locateNodes", {
      context, locator: { type: "css", value: "#entry-0 .tag" },
    });
    await bidi.send("input.performActions", {
      context,
      actions: [{
        type: "pointer", id: "mouse", parameters: { pointerType: "mouse" },
        actions: [{ type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: { sharedId: nodes[0].sharedId } } }],
      }],
    });
    const hovered = await layout(first.layouts);
    expect(hovered.layouts).toBe(first.layouts + 1);
    expect(hovered.width).toBeCloseTo(first.width + 20, 3);
    expect(hovered.passes).toBeLessThanOrEqual(boxes * 4);
  } finally {
    await app.close();
    await server.stop();
  }
});

test("a positioned item that is taken from an earlier pass keeps its place in the tree order", async () => {
  const server = await serveFixture("http-basics");
  const app = await launchWithSession();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/", wait: "complete" });
    const evaluate = async (expression: string) =>
      (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;
    // The inner row is measured and then laid out at its own width. #first
    // grows, so it is laid out again for that width; #second has a width of
    // its own and is taken from the measuring pass. Both are layers at the
    // same z-index, so #second, which is later in the tree, is on top.
    await evaluate(`document.body.innerHTML = \`
      <div style="display: flex">
        <div style="display: flex">
          <div id="first" style="position: relative; z-index: 1; flex-grow: 1; height: 100px">some words</div>
          <div id="second" style="position: relative; z-index: 1; width: 300px; height: 60px; margin-left: -40px"></div>
        </div>
        <div style="width: 200px"></div>
      </div>\`;
      globalThis.targets = [];
      document.addEventListener("mousemove", (event) => targets.push(event.target.id), true);
      0`);
    const edges = JSON.parse(await evaluate(`JSON.stringify(["first", "second"].map((id) => {
      const rect = document.getElementById(id).getBoundingClientRect();
      return [rect.left, rect.right, rect.top];
    }))`));
    const [x, y] = [edges[1][0] + 10, edges[1][2] + 10];
    expect(edges[0][1]).toBeGreaterThan(x);
    await bidi.send("input.performActions", {
      context,
      actions: [{
        type: "pointer", id: "mouse", parameters: { pointerType: "mouse" },
        actions: [{ type: "pointerMove", x, y }],
      }],
    });
    expect(await evaluate("targets.join()")).toBe("second");
  } finally {
    await app.close();
    await server.stop();
  }
});
