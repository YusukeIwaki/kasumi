// input.performActions with a keyboard: the events of a key, typing into
// text controls, Tab, and what Enter and the space bar do.
//
// The expected event sequences were recorded from Chromium with this page.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { click } from "../support/actions";
import type { Json } from "../support/bidi";
import { type Kasumi, launchWithSession } from "../support/kasumi";

const PAGE = `
  <form id="form" action="/nowhere"><input id="who" value="ab"> <input id="other"> <button id="send">Send</button></form>
  <form id="lone"><input id="single"></form>
  <p><textarea id="area"></textarea> <input type="checkbox" id="box"> <button id="plain">Plain</button> <a id="link" href="#x">Link</a></p>
  <p><input id="ro" readonly value="keep"> <input id="off" disabled> <span id="tab" tabindex="0">Tabbable</span> <span id="first" tabindex="1">First</span> <span id="skip" tabindex="-1">Skipped</span> <button id="gone" style="display:none">Gone</button></p>`;

const SCRIPT = `
  globalThis.log = [];
  for (const element of document.querySelectorAll("[id]")) globalThis[element.id] = element;
  for (const type of ["keydown", "keypress", "beforeinput", "input", "keyup", "change", "focus", "blur", "click", "submit"]) {
    document.addEventListener(type, (event) => {
      let text = type + ":" + (event.target.id || event.target.localName);
      if (type.startsWith("key")) text += "(" + [event.key, event.code, event.keyCode, event.shiftKey ? "shift" : ""].filter((part) => part !== "").join(",") + ")";
      if (type === "beforeinput" || type === "input") text += "(" + event.inputType + "," + event.data + ")";
      if (type === "submit") { text += "(" + (event.submitter?.id ?? null) + ")"; event.preventDefault(); }
      log.push(text);
    }, true);
  }`;

// WebDriver's characters for the keys that produce none.
const KEYS: Record<string, string> = {
  Backspace: "\uE003",
  Tab: "\uE004",
  Enter: "\uE006",
  Shift: "\uE008",
  ArrowLeft: "\uE012",
  ArrowRight: "\uE014",
  Control: "\uE009",
  Meta: "\uE03D",
  Home: "\uE011",
  Delete: "\uE017",
};

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await evaluate(`document.body.innerHTML = ${JSON.stringify(PAGE)}`);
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

const keyboard = (actions: Json[]) =>
  kasumi.bidi.send("input.performActions", {
    context,
    actions: [{ type: "key", id: "keys", actions }],
  });

const down = (key: string) => ({ type: "keyDown", value: KEYS[key] ?? key });
const up = (key: string) => ({ type: "keyUp", value: KEYS[key] ?? key });

/** Presses and releases each key in turn. */
const press = (...keys: string[]) => keyboard(keys.flatMap((key) => [down(key), up(key)]));

async function clickOn(selector: string) {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  await click(kasumi.bidi, context, nodes[0]);
  await log();
}

const log = async () => (await evaluate("log.splice(0).join(' ')")) as string;
const focus = (id: string) => evaluate(`${id}.focus(); log.length = 0; 0`);

test("a key that types fires keydown, keypress, beforeinput, input and keyup", async () => {
  await clickOn("#who");
  await press("c");
  expect(await log()).toBe(
    "keydown:who(c,KeyC,67) keypress:who(c,KeyC,99) beforeinput:who(insertText,c) input:who(insertText,c) keyup:who(c,KeyC,67)",
  );
  expect(await evaluate("who.value")).toBe("abc");
});

test("Shift is a key of its own and marks the keys pressed with it", async () => {
  await clickOn("#who");
  await keyboard([down("Shift"), down("D"), up("D"), up("Shift")]);
  expect(await log()).toBe(
    "keydown:who(Shift,ShiftLeft,16,shift) keydown:who(D,KeyD,68,shift) keypress:who(D,KeyD,68,shift) beforeinput:who(insertText,D) input:who(insertText,D) keyup:who(D,KeyD,68,shift) keyup:who(Shift,ShiftLeft,16)",
  );
  expect(await evaluate("who.value")).toBe("abD");
});

test("Backspace and Delete remove text, and the arrow keys move the caret", async () => {
  await clickOn("#who");
  await press("c", "Backspace");
  expect(await log()).toEndWith(
    "keydown:who(Backspace,Backspace,8) beforeinput:who(deleteContentBackward,null) input:who(deleteContentBackward,null) keyup:who(Backspace,Backspace,8)",
  );
  expect(await evaluate("who.value")).toBe("ab");

  await press("ArrowLeft");
  expect(await log()).toBe("keydown:who(ArrowLeft,ArrowLeft,37) keyup:who(ArrowLeft,ArrowLeft,37)");
  await press("x");
  expect(await evaluate("who.value + ' ' + who.selectionStart")).toBe("axb 2");

  await press("Home", "Delete");
  expect(await log()).toEndWith(
    "keydown:who(Delete,Delete,46) beforeinput:who(deleteContentForward,null) input:who(deleteContentForward,null) keyup:who(Delete,Delete,46)",
  );
  expect(await evaluate("who.value + ' ' + who.selectionStart")).toBe("xb 0");
});

test("Tab moves the focus to the next control, after a change event for what was typed", async () => {
  await clickOn("#who");
  await press("c");
  await log();
  await press("Tab");
  expect(await log()).toBe(
    "keydown:who(Tab,Tab,9) change:who blur:who focus:other keyup:other(Tab,Tab,9)",
  );
  expect(await evaluate("document.activeElement.id")).toBe("other");

  await keyboard([down("Shift"), down("Tab"), up("Tab"), up("Shift")]);
  expect(await log()).toBe(
    "keydown:other(Shift,ShiftLeft,16,shift) keydown:other(Tab,Tab,9,shift) blur:other focus:who keyup:who(Tab,Tab,9,shift) keyup:who(Shift,ShiftLeft,16)",
  );
  // Tabbing into a text field selects its text, so typing replaces it.
  expect(await evaluate("[who.selectionStart, who.selectionEnd].join()")).toBe("0,3");
  await press("z");
  expect(await evaluate("who.value")).toBe("z");
});

test("Tab visits what can be focused in order, positive tabindex first, and then leaves the document", async () => {
  const visited: string[] = [];
  for (let i = 0; i < 13; i++) {
    await press("Tab");
    visited.push(
      (await evaluate("document.activeElement.id || document.activeElement.localName")) as string,
    );
  }
  expect(visited.join(" ")).toBe(
    "first who other send single area box plain link ro tab body first",
  );
});

test("the accessibility tree shows what was typed and where the focus is", async () => {
  await clickOn("#other");
  await press("k");
  const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
  const textboxes: Json[] = [];
  const walk = (node: Json) => {
    if (node.role === "textbox") textboxes.push(node);
    for (const child of node.children ?? []) walk(child);
  };
  walk(root);
  expect(textboxes.map((node) => [node.value, node.properties?.focused ?? false])).toEqual([
    ["ab", false],
    ["k", true],
    [undefined, false],
    [undefined, false],
    ["keep", false],
    [undefined, false],
  ]);
});

test("Enter in a field of a form with a submit button clicks that button", async () => {
  await clickOn("#who");
  await press("c");
  await log();
  await press("Enter");
  expect(await log()).toBe(
    "keydown:who(Enter,Enter,13) keypress:who(Enter,Enter,13) beforeinput:who(insertLineBreak,null) change:who click:send submit:form(send) keyup:who(Enter,Enter,13)",
  );
  expect(await evaluate("document.activeElement.id")).toBe("who");
});

test("Enter in the only field of a form without a button submits the form", async () => {
  await clickOn("#single");
  await press("q");
  await log();
  await press("Enter");
  expect(await log()).toBe(
    "keydown:single(Enter,Enter,13) keypress:single(Enter,Enter,13) beforeinput:single(insertLineBreak,null) change:single submit:lone(null) keyup:single(Enter,Enter,13)",
  );
});

test("Enter in a textarea starts a new line", async () => {
  await clickOn("#area");
  await press("a", "Enter", "b");
  expect(await log()).toContain(
    "keypress:area(Enter,Enter,13) beforeinput:area(insertLineBreak,null) input:area(insertLineBreak,null) keyup:area(Enter,Enter,13)",
  );
  expect(await evaluate("area.value")).toBe("a\nb");
});

test("Enter clicks a button when it goes down, the space bar when it comes up", async () => {
  await focus("plain");
  await press("Enter");
  expect(await log()).toBe(
    "keydown:plain(Enter,Enter,13) keypress:plain(Enter,Enter,13) click:plain keyup:plain(Enter,Enter,13)",
  );
  await press(" ");
  expect(await log()).toBe(
    "keydown:plain( ,Space,32) keypress:plain( ,Space,32) keyup:plain( ,Space,32) click:plain",
  );
});

test("the space bar toggles a checkbox, and Enter does not", async () => {
  await focus("box");
  await press(" ");
  expect(await log()).toBe(
    "keydown:box( ,Space,32) keypress:box( ,Space,32) keyup:box( ,Space,32) click:box input:box(undefined,undefined) change:box",
  );
  expect(await evaluate("box.checked")).toBe(true);
  await press("Enter");
  expect(await log()).toBe(
    "keydown:box(Enter,Enter,13) keypress:box(Enter,Enter,13) keyup:box(Enter,Enter,13)",
  );
});

test("Enter follows a link, and the space bar does not", async () => {
  await focus("link");
  await press("Enter");
  expect(await log()).toBe("keydown:link(Enter,Enter,13) click:link keyup:link(Enter,Enter,13)");
  await press(" ");
  expect(await log()).toBe(
    "keydown:link( ,Space,32) keypress:link( ,Space,32) keyup:link( ,Space,32)",
  );
});

test("a read-only field gets the events and keeps its value", async () => {
  await focus("ro");
  await press("a");
  expect(await log()).toBe(
    "keydown:ro(a,KeyA,65) keypress:ro(a,KeyA,97) beforeinput:ro(insertText,a) keyup:ro(a,KeyA,65)",
  );
  expect(await evaluate("ro.value")).toBe("keep");
});

test("with nothing focused, the keys go to the body", async () => {
  await press("a");
  expect(await log()).toBe(
    "keydown:body(a,KeyA,65) keypress:body(a,KeyA,97) keyup:body(a,KeyA,65)",
  );
});

test("cancelling keydown or beforeinput keeps the key from typing", async () => {
  await evaluate(
    `document.addEventListener("keydown", (e) => { if (e.key === "n") e.preventDefault() }); 0`,
  );
  await evaluate(
    `other.addEventListener("beforeinput", (e) => { if (e.data === "m") e.preventDefault() }); 0`,
  );
  await clickOn("#other");
  await press("n");
  expect(await log()).toBe("keydown:other(n,KeyN,78) keyup:other(n,KeyN,78)");
  await press("m");
  expect(await log()).toBe(
    "keydown:other(m,KeyM,77) keypress:other(m,KeyM,109) beforeinput:other(insertText,m) keyup:other(m,KeyM,77)",
  );
  expect(await evaluate("other.value")).toBe("");
});

test("clicking elsewhere after typing reports the change before the focus moves", async () => {
  await clickOn("#other");
  await press("k");
  await log();
  await clickOn2("#plain");
  expect(await log()).toBe("change:other blur:other focus:plain click:plain");
});

/** Like clickOn, but keeps the log. */
async function clickOn2(selector: string) {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: selector },
  });
  await click(kasumi.bidi, context, nodes[0]);
}

test("a field whose value property a framework has wrapped still sees what is typed", async () => {
  // What React does to controlled inputs: it replaces the value property of
  // the element to track what it last set, and compares on every input event.
  await evaluate(`{
    const native = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
    let tracked = other.value;
    Object.defineProperty(other, "value", {
      configurable: true,
      get() { return native.get.call(this); },
      set(value) { tracked = String(value); native.set.call(this, value); },
    });
    globalThis.changes = [];
    other.addEventListener("input", () => {
      const now = native.get.call(other);
      if (now !== tracked) { tracked = now; changes.push(now); }
    });
    0 }`);
  await clickOn("#other");
  await press("h", "i");
  expect(await evaluate("changes.join()")).toBe("h,hi");
});

test("releaseActions releases the keys that are still down", async () => {
  await keyboard([down("Shift"), down("a")]);
  await log();
  await kasumi.bidi.send("input.releaseActions", { context });
  expect(await log()).toBe("keyup:body(a,KeyA,65,shift) keyup:body(Shift,ShiftLeft,16)");
});

test("keys and the mouse can act in the same command, tick by tick", async () => {
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context,
    locator: { type: "css", value: "#other" },
  });
  const origin = { type: "element", element: { sharedId: nodes[0].sharedId } };
  await kasumi.bidi.send("input.performActions", {
    context,
    actions: [
      {
        type: "pointer",
        id: "mouse",
        actions: [
          { type: "pointerMove", x: 0, y: 0, origin },
          { type: "pointerDown", button: 0 },
          { type: "pointerUp", button: 0 },
        ],
      },
      {
        type: "key",
        id: "keys",
        actions: [{ type: "pause" }, { type: "pause" }, { type: "pause" }, down("w"), up("w")],
      },
    ],
  });
  expect(await evaluate("other.value")).toBe("w");
});

test("performActions rejects malformed key actions", async () => {
  for (const actions of [
    [{ type: "keyDown", value: "ab" }],
    [{ type: "keyDown", value: "" }],
    [{ type: "keyDown" }],
    [{ type: "keyPress", value: "a" }],
  ]) {
    const error = await keyboard(actions).catch((e) => e);
    expect(error.code).toBe("invalid argument");
  }
});

test("Shift arrows extend and shrink a selection, then typing replaces it", async () => {
  await focus("who");
  await evaluate('who.value = "abcd"; who.setSelectionRange(4,4)');
  await keyboard([down("Shift"), down("ArrowLeft"), up("ArrowLeft"), down("ArrowLeft"), up("ArrowLeft"), up("Shift")]);
  expect(await evaluate("[who.selectionStart, who.selectionEnd].join()")).toBe("2,4");
  await keyboard([down("Shift"), down("ArrowRight"), up("ArrowRight"), up("Shift")]);
  await press("x");
  expect(await evaluate("who.value")).toBe("abcx");
});

test("copy, cut, select all and paste follow Chromium's editing event order", async () => {
  await focus("who");
  await evaluate(`who.value = "abcd"; who.setSelectionRange(2,4);
    window.changes = [];
    for (const type of ["copy","cut","paste","beforeinput","input"]) {
      who.addEventListener(type, e => changes.push([type,e.inputType,e.data,e.clipboardData?.getData("text/plain")].join(":")));
    }`);
  await keyboard([down("Control"), ...["c", "x", "a", "v"].flatMap(k => [down(k), up(k)]), up("Control")]);
  expect(await evaluate("who.value")).toBe("cd");
  expect(await evaluate("changes.join('|')")).toBe(
    "copy:::|cut:::|beforeinput:deleteByCut::|input:deleteByCut::|paste:::cd|beforeinput:insertFromPaste:cd:|input:insertFromPaste:cd:",
  );
});

test("a cancelled paste leaves the target alone and a custom copy can cross tabs", async () => {
  await focus("who");
  await evaluate(`who.addEventListener("copy", e => { e.clipboardData.setData("text/plain", "saved"); e.preventDefault(); })`);
  await keyboard([down("Meta"), down("c"), up("c"), up("Meta")]);
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await evaluate(`document.body.innerHTML = '<textarea id="dest"></textarea>'; dest.focus();
    dest.addEventListener("paste", e => e.preventDefault(), {once:true})`);
  const paste = () => keyboard([down("Meta"), down("v"), up("v"), up("Meta")]);
  await paste();
  expect(await evaluate("dest.value")).toBe("");
  await paste();
  expect(await evaluate("dest.value")).toBe("saved");
});

// Chromium, with the inputs 40 ms apart: 5 moves and 3 presses. Closer
// together there, some share a frame; kasumi gives each its own.
const FRAMES = `
  globalThis.moves = 0; let pending = null;
  addEventListener("keydown", (e) => { if (pending === e.key) return; pending = e.key; requestAnimationFrame(() => { pending = null; moves++; }); });
  globalThis.presses = 0; let waiting = false;
  addEventListener("mousedown", () => { if (waiting) return; waiting = true; requestAnimationFrame(() => { waiting = false; presses++; }); });`;

test("each key is followed by an animation frame, so a page that moves once a frame sees them all", async () => {
  await evaluate(FRAMES);
  await press("ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight");
  expect(await evaluate("moves")).toBe(5);
});

test("each press of the mouse is followed by an animation frame", async () => {
  await evaluate(FRAMES);
  for (let i = 0; i < 3; i++) await clickOn("#plain");
  expect(await evaluate("presses")).toBe(3);
});
