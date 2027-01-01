// Typing into a contenteditable element: the events of each key, and the
// text the browser inserts when the page does not cancel beforeinput.
//
// The expected event sequences were recorded from Chromium with these pages.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { KEYS, type } from "../support/actions";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

// Listens on the page's document and, where there is one, on the document
// of its iframe.
const RECORD = `{
  globalThis.seen = [];
  const inner = document.querySelector("iframe")?.contentDocument;
  for (const target of inner ? [document, inner] : [document]) {
    for (const type of ["keydown", "keypress", "beforeinput", "input", "keyup"]) {
      target.addEventListener(type, (event) => {
        const detail = event.key ?? event.inputType + "," + event.data;
        seen.push(type + ":" + (event.target.id || event.target.localName) + "(" + detail + ")" + (event.defaultPrevented ? "!" : ""));
      });
    }
  }
}`;

let kasumi: Kasumi;
beforeAll(async () => {
  kasumi = await launchWithSession();
});
afterAll(() => kasumi.close());

async function open(server: FixtureServer, path = "/"): Promise<string> {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}${path}`,
    wait: "complete",
  });
  return context;
}

async function evaluate(context: string, expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

test(
  "a key typed into a contenteditable is inserted, with beforeinput and input around it",
  async () => {
    const server = await serveFixture("editable-key-target");
    try {
      const context = await open(server);
      await evaluate(context, RECORD);
      await type(kasumi.bidi, context, "hi");
      expect(await evaluate(context, "seen.join(' ')")).toBe(
        [
          "keydown:editor(h) keypress:editor(h) beforeinput:editor(insertText,h) input:editor(insertText,h) keyup:editor(h)",
          "keydown:editor(i) keypress:editor(i) beforeinput:editor(insertText,i) input:editor(insertText,i) keyup:editor(i)",
        ].join(" "),
      );
      await expectA11yToMatchGolden(kasumi.bidi, context, "editable-key-target", "typed");
    } finally {
      await server.stop();
    }
  },
);

test(
  "keys reach the focused contenteditable inside an iframe, and a cancelled keypress inserts nothing",
  async () => {
    const server = await serveFixture("iframe-key-target");
    try {
      const context = await open(server);
      await evaluate(context, RECORD);
      await type(kasumi.bidi, context, "hi");
      expect(await evaluate(context, "seen.join(' ')")).toBe(
        [
          "keydown:div(h) keypress:div(h)! keyup:div(h)",
          "keydown:div(i) keypress:div(i)! keyup:div(i)",
        ].join(" "),
      );
      await expectA11yToMatchGolden(kasumi.bidi, context, "iframe-key-target", "typed");
    } finally {
      await server.stop();
    }
  },
);

// Recorded from Chromium: what `steps()` of the page writes down.
test("the window of an iframe is told when the iframe gains and loses the focus", async () => {
  const server = await serveFixture("iframe-key-target");
  try {
    const context = await open(server, "/focus.html");
    expect(JSON.parse(await evaluate(context, "JSON.stringify(steps())"))).toEqual([
      "focus inner window",
      "focus box",
      "box: target true true true",
      "blur box",
      "blur inner window",
      "focus search",
      "search: search false false true",
      "blur search",
      "focus inner window",
      "focus box",
      "box again: target true true true",
      "blur box",
      "blur inner window",
      "focus search",
      "blur search",
      "focus inner window",
      "window: target false true true",
      "blur inner window",
      "focus search",
      "blur search",
      "focus inner window",
      "iframe: target false true true",
    ]);
  } finally {
    await server.stop();
  }
});

test("a modifier released in another document is up in the iframe too", async () => {
  const server = await serveFixture("iframe-key-target");
  try {
    const context = await open(server, "/focus.html");
    await evaluate(context, "box.focus()");
    // Alt goes down in the iframe and up in the document around it.
    await kasumi.bidi.send("input.performActions", {
      context,
      actions: [
        {
          type: "key",
          id: "keyboard",
          actions: [
            { type: "keyDown", value: "\uE00A" },
            { type: "keyDown", value: "/" },
            { type: "keyUp", value: "/" },
            { type: "keyUp", value: "\uE00A" },
          ],
        },
      ],
    });
    expect(await evaluate(context, "document.activeElement.id")).toBe("search");
    await evaluate(context, "box.focus()");
    await type(kasumi.bidi, context, "z");
    expect(await evaluate(context, "keys.join()")).toBe("Alt with Alt,/ with Alt,z");
  } finally {
    await server.stop();
  }
});

// What the host holds and where the caret is after each step, for a host
// that starts with this markup: type "hi", Backspace, ArrowLeft, Delete,
// type "x y", Enter, type "z". Recorded from Chromium.
const EDITS: [string, string[]][] = [
  ["", ["hi @#text:2", "h @#text:1", "h @#text:0", "<br> @host:0", "x y @#text:3", "x y<div><br></div> @DIV:0", "x y<div>z</div> @#text:1"]],
  ["<br>", ["hi @#text:2", "h @#text:1", "h @#text:0", "<br> @host:0", "x y @#text:3", "x y<div><br></div> @DIV:0", "x y<div>z</div> @#text:1"]],
  ["<br><br>", ["hi<br><br> @#text:2", "h<br><br> @#text:1", "h<br><br> @#text:0", "<br><br> @host:0", "x y<br><br> @#text:3", "x y<div><br><br></div> @DIV:0", "x y<div>z<br><br></div> @#text:1"]],
  ["abc", ["hiabc @#text:2", "habc @#text:1", "habc @#text:0", "abc @#text:0", "x yabc @#text:3", "x y<div>abc</div> @#text:0", "x y<div>zabc</div> @#text:1"]],
  ["<p>abc</p>", ["<p>hiabc</p> @#text:2", "<p>habc</p> @#text:1", "<p>habc</p> @#text:0", "<p>abc</p> @#text:0", "<p>x yabc</p> @#text:3", "<p>x y</p><p>abc</p> @#text:0", "<p>x y</p><p>zabc</p> @#text:1"]],
  ["<b>x</b>", ["<b>hix</b> @#text:2", "<b>hx</b> @#text:1", "<b>hx</b> @#text:0", "<b>x</b> @#text:0", "<b>x yx</b> @#text:3", "<b>x y</b><div><b>x</b></div> @#text:0", "<b>x y</b><div><b>zx</b></div> @#text:1"]],
  ["a<br>b", ["hia<br>b @#text:2", "ha<br>b @#text:1", "ha<br>b @#text:0", "a<br>b @#text:0", "x ya<br>b @#text:3", "x y<div>a<br>b</div> @#text:0", "x y<div>za<br>b</div> @#text:1"]],
  ["  ", ["hi @#text:2", "h @#text:1", "h @#text:0", "<br> @host:0", "x y @#text:3", "x y<div><br></div> @DIV:0", "x y<div>z</div> @#text:1"]],
  ["<div>one</div><div>two</div>", ["<div>hione</div><div>two</div> @#text:2", "<div>hone</div><div>two</div> @#text:1", "<div>hone</div><div>two</div> @#text:0", "<div>one</div><div>two</div> @#text:0", "<div>x yone</div><div>two</div> @#text:3", "<div>x y</div><div>one</div><div>two</div> @#text:0", "<div>x y</div><div>zone</div><div>two</div> @#text:1"]],
];
const STEPS = ["hi", KEYS.Backspace, KEYS.ArrowLeft, KEYS.Delete, "x y", KEYS.Enter, "z"];
const READ = `(() => {
  const selection = getSelection();
  const host = document.getElementById("e");
  const node = selection.anchorNode;
  return host.innerHTML + " @" + (node === host ? "host" : node?.nodeName) + ":" + selection.anchorOffset;
})()`;

test.each(EDITS)("editing a host that holds %j goes as in Chromium", async (html, expected) => {
  const server = await serveFixture("editable-key-target");
  try {
    const context = await open(server);
    await evaluate(
      context,
      `document.body.innerHTML = '<div id=e contenteditable>${html}</div>'; getSelection().removeAllRanges(); document.getElementById("e").focus(); 0`,
    );
    const seen: string[] = [];
    for (const step of STEPS) {
      await type(kasumi.bidi, context, step);
      seen.push(String(await evaluate(context, READ)));
    }
    expect(seen).toEqual(expected);
  } finally {
    await server.stop();
  }
});

test("typing over a selection replaces it, and a cancelled beforeinput changes nothing", async () => {
  const server = await serveFixture("editable-key-target");
  try {
    const context = await open(server);
    await evaluate(
      context,
      `document.body.innerHTML = '<div id=e contenteditable>hello world</div>';
       globalThis.host = document.getElementById("e");
       host.focus();
       const range = document.createRange();
       range.setStart(host.firstChild, 2);
       range.setEnd(host.firstChild, 7);
       getSelection().removeAllRanges();
       getSelection().addRange(range);
       globalThis.log = [];
       for (const type of ["beforeinput", "input"]) {
         host.addEventListener(type, (event) => log.push(type + "(" + event.inputType + "," + event.data + "," + event.cancelable + "," + event.getTargetRanges().length + ")"));
       }
       0`,
    );
    await type(kasumi.bidi, context, `X${KEYS.Backspace}${KEYS.Enter}`);
    expect(await evaluate(context, "host.innerHTML")).toBe("he<div>orld</div>");
    // Recorded from Chromium.
    expect(await evaluate(context, "log.join(' ')")).toBe(
      [
        "beforeinput(insertText,X,true,1) input(insertText,X,false,0)",
        "beforeinput(deleteContentBackward,null,true,1) input(deleteContentBackward,null,false,0)",
        "beforeinput(insertParagraph,null,true,1) input(insertParagraph,null,false,0)",
      ].join(" "),
    );
    await evaluate(context, "host.addEventListener('beforeinput', (event) => event.preventDefault()); 0");
    await type(kasumi.bidi, context, "no");
    expect(await evaluate(context, "host.innerHTML")).toBe("he<div>orld</div>");
  } finally {
    await server.stop();
  }
});

test("spaces that would collapse are kept apart with no-break spaces", async () => {
  const server = await serveFixture("editable-key-target");
  try {
    const context = await open(server);
    await evaluate(
      context,
      `document.body.innerHTML = '<div id=e contenteditable>ab</div>'; getSelection().removeAllRanges(); document.getElementById("e").focus(); 0`,
    );
    // Backspace at the start and Delete at the end take nothing.
    await type(kasumi.bidi, context, `${KEYS.Backspace}${KEYS.End}${KEYS.Delete}  c`);
    expect(await evaluate(context, `document.getElementById("e").innerHTML`)).toBe("ab&nbsp; c");
  } finally {
    await server.stop();
  }
});
