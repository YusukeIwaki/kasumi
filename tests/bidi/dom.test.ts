import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type AXNode, format } from "../support/a11y";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("hello-static");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  return result.type === "success" ? result.result.value : result.exceptionDetails.text;
}

test("script.evaluate sees the loaded document", async () => {
  expect(await evaluate("document.title")).toBe("Hello static");
  expect(await evaluate("document.querySelectorAll('li').length")).toBe(2);
  expect(await evaluate("document.readyState")).toBe("complete");
  expect(await evaluate("location.href")).toBe(`${server.origin}/`);
});

test("DOM changes made by script.evaluate show up in the accessibility tree", async () => {
  await evaluate(
    "document.querySelector('h1').textContent = 'Changed'; document.querySelector('ul').remove()",
  );
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  const tree = format(root);
  expect(tree).toContain('heading "Changed" level=1');
  expect(tree).not.toContain("listitem");
});

test("a value that stops matching its pattern becomes invalid, for the tree and for locators", async () => {
  await evaluate(
    `document.body.innerHTML = '<input id="code" pattern="[0-9]{3}" value="123" aria-label="Code">'`,
  );
  const tree = async () =>
    format((await kasumi.bidi.send("kasumi:accessibility.getTree", { context })).root);
  expect(await tree()).toContain('textbox "Code" value="123"\n');
  await evaluate("document.getElementById('code').value = '12a'");
  expect(await tree()).toContain('textbox "Code" value="12a" invalid');
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "accessibility", value: { role: "textbox", name: "Code" } },
  });
  expect(nodes.length).toBe(1);
  await evaluate("document.getElementById('code').value = '456'");
  expect(await tree()).not.toContain("invalid");
});

test("a new context is an empty document with a body", async () => {
  const other = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  const result = await kasumi.bidi.send("script.evaluate", {
    expression:
      "[document.body.childNodes.length, location.href, document.documentElement.outerHTML].join('|')",
    target: { context: other.context },
    awaitPromise: false,
  });
  expect(result.result.value).toBe("0|about:blank|<html><head></head><body></body></html>");
});

test("the host function is not reachable from page scripts", async () => {
  expect(await evaluate("typeof __kasumi_host")).toBe("undefined");
});

// Interfaces are made on first use (docs/engine.md), which must not show.
test("an interface is the same whether a script names it or a node needs it first", async () => {
  // Named before any node of the kind exists.
  expect(await evaluate("typeof HTMLTableRowElement")).toBe("function");
  expect(await evaluate("Object.getPrototypeOf(HTMLTableRowElement) === HTMLElement")).toBe(true);
  expect(await evaluate("document.createElement('tr') instanceof HTMLTableRowElement")).toBe(true);
  // Needed by a node before any script names it.
  expect(
    await evaluate(
      "const a = document.createElement('a'); a.constructor === HTMLAnchorElement && a.constructor.name",
    ),
  ).toBe("HTMLAnchorElement");
  expect(await evaluate("new SubmitEvent('submit') instanceof Event")).toBe(true);
  expect(await evaluate("document.location === location && location === window.location")).toBe(
    true,
  );
});

test("interface names are not enumerable and can be overwritten", async () => {
  expect(await evaluate("'HTMLSpanElement' in window")).toBe(true);
  expect(await evaluate("Object.keys(window).includes('HTMLSpanElement')")).toBe(false);
  expect(await evaluate("window.HTMLSpanElement = 1; HTMLSpanElement")).toBe(1);
  expect(await evaluate("document.createElement('span') instanceof HTMLElement")).toBe(true);
  expect(await evaluate("HTMLSpanElement")).toBe(1);
});

test("a canvas has a size and a context that draws nothing", async () => {
  await evaluate(
    "document.body.innerHTML = '<canvas id=plain></canvas><canvas id=sized width=640 height=\"24px\"></canvas>'; globalThis.plain = document.getElementById('plain'); globalThis.sized = document.getElementById('sized')",
  );
  expect(await evaluate("plain instanceof HTMLCanvasElement")).toBe(true);
  expect(await evaluate("[plain.width, plain.height, sized.width, sized.height].join()")).toBe(
    "300,150,640,24",
  );
  expect(await evaluate("sized.width = 10; sized.getAttribute('width')")).toBe("10");
  // Nothing is drawn, but a page that paints gets a context to paint on.
  // Any other kind of context is not supported.
  expect(await evaluate("String(plain.getContext('2d'))")).toBe(
    "[object CanvasRenderingContext2D]",
  );
  expect(await evaluate("plain.getContext('2d').measureText('abc').width > 0")).toBe(true);
  expect(await evaluate("String(plain.getContext('webgl'))")).toBe("null");
});

test("a change of the selection is announced once, in a later task", async () => {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression: `(async () => {
      const seen = [];
      document.addEventListener("selectionchange", (event) => seen.push(event.target === document));
      const text = document.querySelector("h1").firstChild;
      getSelection().collapse(text, 1);
      getSelection().extend(text, 3);
      seen.push("set");
      await new Promise((resolve) => setTimeout(resolve, 50));
      return seen.join() + " " + getSelection().toString().length;
    })()`,
    target: { context },
    awaitPromise: true,
  });
  expect(result.result).toEqual({ type: "string", value: "set,true 2" });
});

test("DOM exceptions carry their name", async () => {
  expect(
    await evaluate(
      "try { document.body.appendChild(document.documentElement) } catch (e) { e.name }",
    ),
  ).toBe("HierarchyRequestError");
});

test("an inline element has a box for each line it is on", async () => {
  // The widths of words are approximate, so this is told by relations, not
  // by the numbers of Chromium.
  await evaluate(`
    document.body.innerHTML =
      '<p id="p" style="width: 200px; margin: 0"><span id="short">one</span> <span id="long"><b>two</b> ' +
      'words words words words words words words words words words</span></p><span id="empty"></span>';
    0`);
  type Box = { left: number; top: number; width: number; height: number };
  const rects = async (id: string): Promise<Box[]> =>
    JSON.parse(
      (await evaluate(
        `JSON.stringify([...document.getElementById("${id}").getClientRects()].map(({ left, top, width, height }) => ({ left, top, width, height })))`,
      )) as string,
    );
  const none: Box = { left: NaN, top: NaN, width: NaN, height: NaN };
  const short = await rects("short");
  expect(short.length).toBe(1);
  const one = short[0] ?? none;
  expect(one.width).toBeGreaterThan(0);
  expect(one.height).toBeGreaterThan(0);

  const long = await rects("long");
  expect(long.length).toBeGreaterThan(1);
  const [first, second, last] = [long[0] ?? none, long[1] ?? none, long.at(-1) ?? none];
  // The first line starts after "one"; the others at the left of the block.
  expect(first.left).toBeGreaterThan(one.left + one.width - 1);
  expect(second.left).toBe(one.left);
  expect(second.top).toBeGreaterThan(first.top);
  for (const { width } of long) expect(width).toBeLessThanOrEqual(200);

  // The bounding box is the union of the lines.
  const box = JSON.parse(
    (await evaluate(
      `JSON.stringify(document.getElementById("long").getBoundingClientRect())`,
    )) as string,
  );
  expect(box.left).toBe(one.left);
  expect(box.top).toBe(first.top);
  expect(box.bottom).toBe(last.top + last.height);
  expect(await evaluate(`document.getElementById("empty").getClientRects().length`)).toBe(0);
  expect(await evaluate(`document.getElementById("empty").getBoundingClientRect().width`)).toBe(0);
});

test("a computed style lists the properties it has", async () => {
  const names = JSON.parse(
    (await evaluate(`
      const style = getComputedStyle(document.body);
      const names = [];
      for (let index = 0; index < style.length; index++) names.push(style[index]);
      JSON.stringify(names)`)) as string,
  ) as string[];
  expect(names.length).toBeGreaterThan(30);
  expect(names).toEqual([...names].sort());
  expect(names).toContain("display");
  expect(names).toContain("margin-top");
  // Every listed property has a value.
  const empty = await evaluate(`
    const computed = getComputedStyle(document.body);
    JSON.stringify([...computed].filter((name) => computed.getPropertyValue(name) === ""))`);
  expect(empty).toBe("[]");
  expect(await evaluate(`getComputedStyle(document.body).item(0)`)).toBe(names[0]);
  expect(await evaluate(`getComputedStyle(document.body).item(9999)`)).toBe("");
});

// The normalized goldens omit CDP's editable property. Check it on the raw tree.
test("contenteditable inherits its mode until an explicit false", async () => {
  await evaluate(`document.body.innerHTML =
    '<div contenteditable role="textbox">rich<span contenteditable="false">fixed</span></div>' +
    '<div contenteditable="plaintext-only" role="textbox" aria-multiline="false">plain</div>'`);
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  const boxes: AXNode[] = [];
  function visit(node: AXNode) {
    if (node.role === "textbox" || node.role === "StaticText") boxes.push(node);
    for (const child of node.children ?? []) visit(child);
  }
  visit(root);
  expect(boxes.map(node => node.properties?.editable)).toEqual([
    "richtext", "richtext", undefined, "plaintext", "plaintext",
  ]);
  expect(boxes[0]!.properties?.multiline).toBe(true);
  expect(boxes[3]!.properties?.multiline).toBeUndefined();
});
