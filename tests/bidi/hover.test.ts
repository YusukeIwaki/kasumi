// Moving the pointer: the events of entering and leaving elements, and
// `:hover`. What is expected was recorded from Chromium with the same page
// and the same moves.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `<style>
  body { margin: 0 }
  #outer { width: 300px; height: 300px }
  #inner { width: 100px; height: 100px }
  #other { width: 300px; height: 100px }
  #tool { display: none; width: 50px; height: 20px }
  #other:hover #tool { display: block }
  </style>
  <div id="outer"><div id="inner"></div></div>
  <div id="other"><button id="tool">Remove</button></div>`;

const SCRIPT = `
  globalThis.log = [];
  const name = (node) => (node ? node.id || node.localName || "document" : "none");
  for (const type of ["pointerover", "pointerout", "pointermove", "mouseover", "mouseout", "mousemove"]) {
    document.addEventListener(type, (event) => log.push(type + ":" + name(event.target) + "(" + name(event.relatedTarget) + ")"), true);
  }
  for (const type of ["pointerenter", "pointerleave", "mouseenter", "mouseleave"]) {
    for (const element of document.querySelectorAll("[id]")) {
      element.addEventListener(type, (event) => log.push(type + "@" + element.id + "(" + name(event.relatedTarget) + ")"));
    }
  }`;

// Where the pointer goes, and what Chromium tells the page each time.
const MOVES: [number, number, string][] = [
  [50, 50, "pointerover:inner(none) pointerenter@outer(none) pointerenter@inner(none) mouseover:inner(none) mouseenter@outer(none) mouseenter@inner(none) pointermove:inner(none) mousemove:inner(none)"],
  [60, 60, "pointermove:inner(none) mousemove:inner(none)"],
  [200, 200, "pointerout:inner(outer) pointerleave@inner(outer) pointerover:outer(inner) mouseout:inner(outer) mouseleave@inner(outer) mouseover:outer(inner) pointermove:outer(none) mousemove:outer(none)"],
  [50, 350, "pointerout:outer(other) pointerleave@outer(other) pointerover:other(outer) pointerenter@other(outer) mouseout:outer(other) mouseleave@outer(other) mouseover:other(outer) mouseenter@other(outer) pointermove:other(none) mousemove:other(none)"],
  [25, 310, "pointerout:other(tool) pointerover:tool(other) pointerenter@tool(other) mouseout:other(tool) mouseover:tool(other) mouseenter@tool(other) pointermove:tool(none) mousemove:tool(none)"],
  [600, 600, "pointerout:tool(html) pointerleave@tool(html) pointerleave@other(html) pointerover:html(tool) mouseout:tool(html) mouseleave@tool(html) mouseleave@other(html) mouseover:html(tool) pointermove:html(none) mousemove:html(none)"],
];

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("http-basics");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
  await evaluate(`document.body.innerHTML = ${JSON.stringify(PAGE)}`);
  await evaluate(SCRIPT);
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

async function moveTo(x: number, y: number) {
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [
      { type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: [{ type: "pointerMove", x, y }] },
    ],
  });
}

test("moving the pointer tells the elements it enters and leaves, like Chromium", async () => {
  for (const [x, y, expected] of MOVES) {
    await moveTo(x, y);
    expect(await evaluate("log.splice(0).join(' ')")).toBe(expected);
  }
});

test(":hover matches what the pointer is over and what that is in", async () => {
  const hovered = `[...document.querySelectorAll(":hover")].map((element) => element.id || element.localName).join()`;
  expect(await evaluate(hovered)).toBe("");
  await moveTo(50, 50);
  expect(await evaluate(hovered)).toBe("html,body,outer,inner");
  await moveTo(50, 350);
  expect(await evaluate(hovered)).toBe("html,body,other");
  // What :hover shows can be clicked.
  expect(await evaluate("getComputedStyle(tool).display")).toBe("block");
  await moveTo(25, 310);
  expect(await evaluate(hovered)).toBe("html,body,other,tool");
});

test("a color change reaches descendants and painting while boxes and refs stay put", async () => {
  await evaluate(`document.body.innerHTML = '<style>body{margin:0} a{display:block;width:120px;color:blue} a:hover{color:#cc3434} aside a:focus{display:none}</style><a href="#go"><span>Link</span></a>'`);
  const read = async () => evaluate(`["a","span"].map(s => {
    const e = document.querySelector(s);
    return [getComputedStyle(e).color, e.getBoundingClientRect().width].join(":");
  }).join("|")`);
  const snapshot = async () => (await kasumi.bidi.send("kasumi:agent.snapshot", { context })).snapshot;
  const screenshot = async () => (await kasumi.bidi.send("browsingContext.captureScreenshot", { context })).data;
  const first = await snapshot();
  const before = await read();
  const image = await screenshot();
  await moveTo(10, 10);
  expect(before).toContain("rgb(0, 0, 255)");
  expect(await read()).toBe(before.replaceAll("rgb(0, 0, 255)", "rgb(204, 52, 52)"));
  expect(await snapshot()).toBe(first);
  expect(await screenshot()).not.toBe(image);
  await moveTo(400, 400);
  expect(await read()).toBe(before);
  expect(await screenshot()).toBe(image);
});

test("each event sees the path and listeners left by the previous event", async () => {
  await evaluate(`
    globalThis.order = [];
    outer.addEventListener("pointerover", e => {
      order.push("capture:" + e.buttons);
      e.preventDefault();
      other.appendChild(inner);
      other.addEventListener("mouseover", e => order.push("new:" + e.target.id));
    }, true);
    outer.addEventListener("pointerover", e => order.push("bubble:" + e.defaultPrevented));
    inner.addEventListener("pointermove", e => order.push("move:" + e.buttons));
    inner.addEventListener("mousemove", e => order.push("mouse:" + e.buttons));
  `);
  await moveTo(50, 50);
  expect(await evaluate("order.join(' ')")).toBe("capture:0 bubble:true new:inner move:0 mouse:0");
});

test("a cancelled pointerdown suppresses mouse movement while the button is held", async () => {
  await evaluate(`
    globalThis.order = [];
    inner.addEventListener("pointerdown", e => e.preventDefault());
    for (const type of ["pointermove", "mousemove"]) {
      document.addEventListener(type, e => order.push(type + ":" + e.buttons));
    }
  `);
  await kasumi.bidi.send("input.performActions", {
    context, actions: [{ type: "pointer", id: "mouse", actions: [
      { type: "pointerMove", x: 20, y: 20 }, { type: "pointerDown", button: 0 },
      { type: "pointerMove", x: 30, y: 30 }, { type: "pointerUp", button: 0 },
    ] }],
  });
  expect(await evaluate("order.join(' ')")).toBe("pointermove:0 mousemove:0 pointermove:1");
});

test("hover through :not(), :has() and inherited custom properties", async () => {
  await evaluate(`document.body.innerHTML = \`<style>
    body{margin:0} section{--size:12px} section:has(a:hover){--size:24px}
    a{display:block;height:40px} a:not(:hover) + p{color:red}
    p{font-size:var(--size);color:blue}
    </style><section><a>Here</a><p>After</p></section>\``);
  const read = () => evaluate(`(() => {
    const style = getComputedStyle(document.querySelector("p"));
    return style.color + " " + style.fontSize;
  })()`);
  expect(await read()).toBe("rgb(255, 0, 0) 12px");
  await moveTo(10, 10);
  expect(await read()).toBe("rgb(0, 0, 255) 24px");
  await moveTo(10, 200);
  expect(await read()).toBe("rgb(255, 0, 0) 12px");
});
