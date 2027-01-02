// input.performActions with a mouse: hit testing, the events of a click, and
// what a click does by default.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { click } from "../support/actions";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const PAGE = `
  <p id="outer"><button id="plain">Count</button> <span id="count">0</span></p>
  <p><input type="checkbox" id="box"> <label for="box" id="label">Remember</label></p>
  <p><label id="wrap">Wrapped <input type="checkbox" id="inner"></label></p>
  <p><input type="radio" name="size" id="small" checked> <input type="radio" name="size" id="large"></p>
  <p><button id="off" disabled>Off</button> <input type="checkbox" id="stubborn"></p>
  <p><a id="link" href="LINK"><b id="bold">Go</b> there</a></p>
  <div id="far" style="margin-top: 3000px">Far away</div>
  <p><button id="below">Below</button></p>`;

const SCRIPT = `
  globalThis.log = [];
  // The tests refer to the elements by their ids.
  for (const element of document.querySelectorAll("[id]")) globalThis[element.id] = element;
  for (const type of ["pointerdown", "mousedown", "focus", "pointerup", "mouseup", "click", "input", "change"]) {
    document.addEventListener(type, (event) => log.push(type + ":" + (event.target.id || event.target.localName)), true);
  }
  plain.addEventListener("click", () => (count.textContent = Number(count.textContent) + 1));
  stubborn.addEventListener("click", (event) => event.preventDefault());`;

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
  await evaluate(
    `document.body.innerHTML = ${JSON.stringify(PAGE.replace("LINK", `${server.origin}/length`))}`,
  );
  await evaluate(SCRIPT);
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
    serializationOptions: { maxObjectDepth: 0 },
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

async function node(selector: string): Promise<Json> {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  return nodes[0];
}

const clickOn = async (selector: string) => click(kasumi.bidi, context, await node(selector));
const log = async () => (await evaluate("log.splice(0).join(' ')")) as string;

/** The lines of the accessibility tree that mention `text`, trimmed. */
async function treeLines(text: string): Promise<string[]> {
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  const lines: string[] = [];
  const walk = (ax: Json) => {
    const properties = Object.entries(ax.properties ?? {})
      .map(([key, value]) => (value === true ? key : `${key}=${value}`))
      .sort();
    const line = [ax.role, JSON.stringify(ax.name ?? ""), ...properties].join(" ");
    if (line.includes(text)) lines.push(line);
    for (const child of ax.children ?? []) walk(child);
  };
  walk(root);
  return lines;
}

const pointer = (actions: Json[]) =>
  kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions }],
  });

test("a click fires the pointer and mouse events on the element, then click", async () => {
  await clickOn("#plain");
  expect(await log()).toBe(
    "pointerdown:plain mousedown:plain focus:plain pointerup:plain mouseup:plain click:plain",
  );
  expect(await evaluate("count.textContent")).toBe("1");
});

test("the events are trusted and carry where the pointer is", async () => {
  await evaluate(`plain.addEventListener("click", (event) => (globalThis.seen =
    [event.isTrusted, event.constructor.name, event.button, event.detail, event.clientX > 0, event.clientY > 0].join()))`);
  await clickOn("#plain");
  expect(await evaluate("seen")).toBe("true,PointerEvent,0,1,true,true");
});

test("a click focuses a button, which the accessibility tree shows", async () => {
  expect(await treeLines('button "Count"')).toEqual(['button "Count"']);
  await clickOn("#plain");
  expect(await treeLines('button "Count"')).toEqual(['button "Count" focused']);
  expect(await evaluate("document.activeElement.id")).toBe("plain");

  // Clicking what cannot be focused takes the focus away again.
  await clickOn("#count");
  expect(await treeLines('button "Count"')).toEqual(['button "Count"']);
  expect(await evaluate("document.activeElement === document.body")).toBe(true);
});

test("a click checks a checkbox", async () => {
  await clickOn("#box");
  expect(await log()).toEndWith("click:box input:box change:box");
  expect(await treeLines('"Remember"')).toContain('checkbox "Remember" checked focused');
  await clickOn("#box");
  expect(await treeLines('"Remember"')).toContain('checkbox "Remember" focused');
});

test("a click on a label clicks its control", async () => {
  await clickOn("#label");
  expect(await log()).toEndWith("click:label focus:box click:box input:box change:box");
  expect(await evaluate("box.checked")).toBe(true);

  await clickOn("#wrap");
  expect(await evaluate("inner.checked")).toBe(true);
  expect(await evaluate("document.activeElement.id")).toBe("inner");
});

test("a click selects a radio button and deselects the other of its group", async () => {
  await clickOn("#large");
  expect(await evaluate("[small.checked, large.checked].join()")).toBe("false,true");
});

test("a click handler can prevent the default action", async () => {
  await clickOn("#stubborn");
  expect(await evaluate("stubborn.checked")).toBe(false);
  expect(await log()).not.toContain("change");
});

test("a disabled control gets the pointer events, and is not clicked", async () => {
  await clickOn("#off");
  expect(await log()).toBe("pointerdown:off pointerup:off");
});

test("a click on a link, or on something inside it, navigates", async () => {
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext.load"] });
  await clickOn("#bold");
  const loaded = await kasumi.bidi.waitForEvent("browsingContext.load");
  expect(loaded.params.url).toBe(`${server.origin}/length`);
  expect(await evaluate("document.title")).toBe("Content-Length");
});

test("a link whose click was cancelled does not navigate", async () => {
  await evaluate(`link.addEventListener("click", (event) => event.preventDefault())`);
  await clickOn("#link");
  await Bun.sleep(100);
  expect(await evaluate("location.href")).toBe("about:blank");
});

test("the element at the pointer is clicked, wherever the pointer came from", async () => {
  const position = await evaluate(`{
    globalThis.at = [];
    document.addEventListener("click", (event) => at.push(event.clientX, event.clientY, event.target.id));
    0 }`);
  expect(position).toBe(0);
  await clickOn("#plain");
  const [x, y] = ((await evaluate("at.join()")) as string).split(",").map(Number);

  // The same point, given in viewport coordinates and then relative to the pointer.
  await pointer([
    { type: "pointerMove", x: 0, y: 0 },
    { type: "pointerMove", x: x!, y: y!, origin: "viewport" },
    { type: "pointerMove", x: 0, y: 0, origin: "pointer" },
    { type: "pointerDown", button: 0 },
    { type: "pause", duration: 1 },
    { type: "pointerUp", button: 0 },
  ]);
  expect(await evaluate("at.join()")).toBe(`${x},${y},plain,${x},${y},plain`);
});

test("pressing on one element and releasing on another clicks their common ancestor", async () => {
  await pointer([
    { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: await node("#plain") } },
    { type: "pointerDown", button: 0 },
    { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: await node("#count") } },
    { type: "pointerUp", button: 0 },
  ]);
  expect(await log()).toEndWith("pointerup:count mouseup:count click:outer");
});

test("releaseActions releases a button that is still down", async () => {
  await pointer([
    { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: await node("#plain") } },
    { type: "pointerDown", button: 0 },
  ]);
  expect(await log()).not.toContain("click");
  await kasumi.bidi.send("input.releaseActions", { context });
  expect(await log()).toBe("pointerup:plain mouseup:plain click:plain");
});

test("an element below the viewport can be clicked without scrolling to it", async () => {
  await clickOn("#far");
  expect(await log()).toEndWith("click:far");
  expect(await evaluate("scrollY")).toBe(0);
});

test("a point outside the document fails with move target out of bounds", async () => {
  const error = await pointer([{ type: "pointerMove", x: -1, y: 10 }]).catch((e) => e);
  expect(error.code).toBe("move target out of bounds");
});

test("an element that is not laid out fails with move target out of bounds", async () => {
  await evaluate("far.style.display = 'none'; 0");
  const error = await clickOn("#far").catch((e) => e);
  expect(error.code).toBe("move target out of bounds");
});

test("an unknown element origin fails with no such node", async () => {
  const error = await pointer([
    { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: { sharedId: "x" } } },
  ]).catch((e) => e);
  expect(error.code).toBe("no such node");
});

/** A scrollIntoView action on a node, and a click on it, as one performActions. */
const scrollAndClick = (target: Json, scroll: Json = {}) => {
  const origin = { type: "element", element: { sharedId: target.sharedId } };
  return kasumi.bidi.send("input.performActions", {
    context,
    actions: [
      { type: "none", id: "none", actions: [{ type: "scrollIntoView", element: origin, ...scroll }] },
      {
        type: "pointer",
        id: "mouse",
        parameters: { pointerType: "mouse" },
        actions: [
          { type: "pause" },
          { type: "pointerMove", x: 0, y: 0, origin },
          { type: "pointerDown", button: 0 },
          { type: "pointerUp", button: 0 },
        ],
      },
    ],
  });
};

test("scrollIntoView, then a click, reaches a button below the viewport", async () => {
  expect(await evaluate("below.getBoundingClientRect().top > 1024")).toBe(true);
  await scrollAndClick(await node("#below"));
  expect(await log()).toEndWith("click:below");
  // The viewport has moved to the button, and the click was where it is now.
  expect(await evaluate("scrollY > 0")).toBe(true);
  expect(await evaluate("below.getBoundingClientRect().bottom <= 1024")).toBe(true);

  const before = await evaluate("scrollY");
  await scrollAndClick(await node("#below"), { onlyIfNecessary: true, block: "center", inline: "start" });
  expect(await log()).toEndWith("click:below");
  expect(await evaluate("scrollY")).toBe(before);
});

test("a malformed scrollIntoView is an invalid argument, and nothing is performed", async () => {
  const target = await node("#below");
  const origin = { type: "element", element: { sharedId: target.sharedId } };
  for (const scroll of [
    { element: undefined },
    { element: "viewport" },
    { element: { sharedId: target.sharedId } },
    { element: { type: "element", element: {} } },
    { onlyIfNecessary: "yes" },
    { block: "top" },
    { block: 1 },
    { inline: "middle" },
    { inline: null },
  ]) {
    const error = await scrollAndClick(target, scroll).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
  expect(await log()).toBe("");
  // Only a source of type "none" scrolls.
  const error = await pointer([{ type: "scrollIntoView", element: origin }]).catch((e) => e);
  expect(error.code).toBe("invalid argument");
});

test("scrollIntoView of an unknown node fails with no such node", async () => {
  const error = await scrollAndClick({ sharedId: "x" }).catch((e) => e);
  expect(error.code).toBe("no such node");
});

test("scrollIntoView of an element that is not laid out fails", async () => {
  await evaluate("below.style.display = 'none'; 0");
  const error = await scrollAndClick(await node("#below")).catch((e) => e);
  expect(error.code).toBe("move target out of bounds");
  expect(await log()).toBe("");
});

test("performActions rejects malformed actions", async () => {
  for (const actions of [
    [{ type: "pointerMove", x: "1", y: 0 }],
    [{ type: "pointerMove", x: 1, y: 0, origin: "moon" }],
    [{ type: "pointerDown" }],
    [{ type: "pointerUp", button: -1 }],
    [{ type: "pause", duration: -1 }],
    [{ type: "teleport" }],
  ]) {
    const error = await pointer(actions).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
  const noActions = await kasumi.bidi.send("input.performActions", { context }).catch((e) => e);
  expect(noActions.code).toBe("invalid argument");
});

test("performActions in an unknown context fails with no such frame", async () => {
  const error = await kasumi.bidi
    .send("input.performActions", { context: "nope", actions: [] })
    .catch((e) => e);
  expect(error.code).toBe("no such frame");
});

test("input sources that are not implemented say so", async () => {
  const error = await kasumi.bidi
    .send("input.performActions", {
      context,
      actions: [
        {
          type: "pointer",
          id: "finger",
          parameters: { pointerType: "touch" },
          actions: [{ type: "pointerDown", button: 0 }],
        },
      ],
    })
    .catch((e) => e);
  expect(error.code).toBe("unsupported operation");
});

test("getModifierState tracks Shift through keyboard and pointer events", async () => {
  await evaluate(`globalThis.states = [];
    for (const type of ["keydown", "pointerdown", "click", "keyup"]) {
      document.addEventListener(type, event => states.push(type + ":" + event.getModifierState("Shift")));
    }`);
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "key", id: "keyboard", actions: [{ type: "keyDown", value: "\uE008" }] }],
  });
  // click releases all input sources, including the held Shift key.
  await clickOn("#plain");
  expect(await evaluate("states.join(' ')")).toBe("keydown:true pointerdown:true click:true keyup:false");
});

// Recorded in Chromium with the same BiDi actions. Only the two children
// and their common ancestor have ids, so document boundaries are omitted.
const moveTo = (x: number) => ({ type: "pointerMove", x, y: 50 });
const pressButton = (button: number) => [{ type: "pointerDown", button }, { type: "pointerUp", button }];

test("moving between siblings leaves and enters only the changed part of the path", async () => {
  await evaluate(`document.body.innerHTML = '<style>body{margin:0}#group{display:flex}#left,#right{width:100px;height:90px}#tip{display:none}#left:hover #tip{display:block}</style><div id="group"><div id="left"><span id="tip">Help</span></div><div id="right"></div></div>';
    window.moves = [];
    for (const type of "pointerover pointerenter pointermove pointerout pointerleave mouseover mouseenter mousemove mouseout mouseleave".split(" ")) {
      document.addEventListener(type, e => {
        if (e.target.id) moves.push([e.type, e.target.id, e.relatedTarget?.id, e.button, Number(e.bubbles)].join(":"));
      }, true);
    }`);
  expect(await treeLines('StaticText "Help"')).toEqual([]);
  await pointer([moveTo(50)]);
  expect(await treeLines('StaticText "Help"')).toEqual(['StaticText "Help"']);
  expect(await evaluate('group.matches(":hover")')).toBe(true);
  await pointer([moveTo(150)]);
  expect(await treeLines('StaticText "Help"')).toEqual([]);
  expect(await evaluate("moves.join(' ')")).toBe([
    "pointerover:left::-1:1 pointerenter:group::-1:0 pointerenter:left::-1:0",
    "mouseover:left::0:1 mouseenter:group::0:0 mouseenter:left::0:0",
    "pointermove:left::-1:1 mousemove:left::0:1",
    "pointerout:left:right:-1:1 pointerleave:left:right:-1:0",
    "pointerover:right:left:-1:1 pointerenter:right:left:-1:0",
    "mouseout:left:right:0:1 mouseleave:left:right:0:0",
    "mouseover:right:left:0:1 mouseenter:right:left:0:0",
    "pointermove:right::-1:1 mousemove:right::0:1",
  ].join(" "));
});

test("right and middle buttons, active state and double clicks", async () => {
  await evaluate(`window.buttonsSeen = [];
    for (const type of "pointerdown mousedown contextmenu pointerup mouseup auxclick click dblclick".split(" ")) {
      plain.addEventListener(type, e => {
        buttonsSeen.push([e.type,e.button,e.buttons,e.detail].join(":"));
        if (type === "contextmenu") e.preventDefault();
      });
    }`);
  const move = { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: await node("#plain") } };
  await pointer([move, ...pressButton(2), ...pressButton(1), { type: "pointerDown", button: 0 }]);
  expect(await evaluate('plain.matches(":active") && outer.matches(":active")')).toBe(true);
  await pointer([{ type: "pointerUp", button: 0 }, ...pressButton(0)]);
  expect(await evaluate('plain.matches(":active")')).toBe(false);
  expect(await evaluate("buttonsSeen.join(' ')")).toBe([
    "pointerdown:2:2:0 mousedown:2:2:1 contextmenu:2:2:0 pointerup:2:0:0 mouseup:2:0:1 auxclick:2:0:1",
    "pointerdown:1:4:0 mousedown:1:4:1 pointerup:1:0:0 mouseup:1:0:1 auxclick:1:0:1",
    "pointerdown:0:1:0 mousedown:0:1:1 pointerup:0:0:0 mouseup:0:0:1 click:0:0:1",
    "pointerdown:0:1:0 mousedown:0:1:2 pointerup:0:0:0 mouseup:0:0:2 click:0:0:2 dblclick:0:0:2",
  ].join(" "));
});

for (const cause of ["focus", "mousedown"]) {
  test(`release hits the exposed sibling after ${cause} changes the pressed button`, async () => {
    await evaluate(`document.body.innerHTML = '<style>button{position:absolute;left:20px;top:20px;width:100px;height:40px}${cause === "focus" ? "#front:focus{display:none}" : ""}</style><div id="parent"><button id="back">Back</button><button id="front">Front</button></div>'`);
    if (cause === "mousedown") {
      await evaluate(`document.querySelector('#front').addEventListener('mousedown', e => e.target.style.left = '300px')`);
    }
    await clickOn("#front");
    expect(await log()).toEndWith("pointerup:back mouseup:back click:parent");
  });
}

for (const change of [
  "display:none", "position:absolute;left:300px", "width:0", "pointer-events:none", "z-index:-1",
]) {
  test(`release is hit-tested again after pointerdown changes ${change}`, async () => {
    await evaluate(`document.body.innerHTML = '<style>body{margin:0}div{position:absolute;left:0;top:0;width:90px;height:40px} #front{z-index:2}</style><div id=back></div><div tabindex=0 id=front></div>';
      front.onpointerdown = () => { front.style.cssText = "${change}"; }`);
    await pointer([{ type: "pointerMove", x: 30, y: 15 }, { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }]);
    const events = await log();
    expect(events).toContain("pointerdown:front");
    expect(events).toContain("pointerup:back");
    expect(events).not.toContain("click:front");
  });
}

test("a CSSOM edit during the press moves the target before release", async () => {
  await evaluate(`document.body.innerHTML = '<style>body{margin:0} a{display:block;height:40px} a:hover{color:red}</style><a href="#go" id=front>Link</a><button id=back>Other</button>';
    front.onpointerdown = () => document.querySelector("style").sheet.insertRule("a {display:none}", 2)`);
  await clickOn("#front");
  const events = await log();
  expect(events).toContain("pointerdown:front");
  expect(events).not.toContain("pointerup:front");
  expect(events).not.toContain("click:front");
  expect(await evaluate("location.hash")).toBe("");
});
