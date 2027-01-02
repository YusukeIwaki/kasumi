// kasumi:agent.snapshot: the snapshot of a page for an agent, in the form
// of Playwright's ariaSnapshot (mode "ai").
//
// What a page looks like in it is compared with Playwright's own output in
// the goldens (tests/golden). Here: what changes from one snapshot to the
// next. The cases follow Playwright's unit tests of the same
// (tests/page/page-aria-snapshot-ai.spec.ts), and so do the expected texts.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { click } from "../support/actions";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
}

async function setContent(html: string) {
  await evaluate(`document.body.innerHTML = ${JSON.stringify(html)}`);
}

async function snapshot(): Promise<string> {
  const result = await kasumi.bidi.send("kasumi:agent.snapshot", { context });
  return result.snapshot;
}

/** Removes the indentation the expected text has in this file. */
function yaml(text: string): string {
  const lines = text.split("\n").filter((line) => line.trim() !== "");
  const indent = Math.min(...lines.map((line) => line.length - line.trimStart().length));
  return lines.map((line) => line.slice(indent)).join("\n");
}

test("an empty document has an empty snapshot", async () => {
  expect(await snapshot()).toBe("");
});

test("an element keeps its ref while its role and name stay the same", async () => {
  await setContent("<button>One</button><button id=two>Two</button><button>Three</button>");
  expect(await snapshot()).toBe(
    yaml(`
      - generic [active] [ref=e1]:
        - button "One" [ref=e2]
        - button "Two" [ref=e3]
        - button "Three" [ref=e4]`),
  );
  expect(await snapshot()).toContain('- button "Two" [ref=e3]');

  await evaluate(`document.getElementById("two").textContent = "Not Two"`);
  expect(await snapshot()).toBe(
    yaml(`
      - generic [active] [ref=e1]:
        - button "One" [ref=e2]
        - button "Not Two" [ref=e5]
        - button "Three" [ref=e4]`),
  );
});

test("an element that is added gets the next ref, wherever it is", async () => {
  await setContent("<button>One</button><button>Two</button>");
  await snapshot();
  await evaluate(`document.body.insertAdjacentHTML("afterbegin", "<button>Zero</button>")`);
  expect(await snapshot()).toBe(
    yaml(`
      - generic [active] [ref=e1]:
        - button "Zero" [ref=e4]
        - button "One" [ref=e2]
        - button "Two" [ref=e3]`),
  );
});

test("the focused element is the active one", async () => {
  await setContent('<input id=one placeholder="First input"><input id=two placeholder="Second input">');
  expect(await snapshot()).toBe(
    yaml(`
      - generic [active] [ref=e1]:
        - textbox "First input" [ref=e2]
        - textbox "Second input" [ref=e3]`),
  );
  await evaluate(`document.getElementById("two").focus()`);
  expect(await snapshot()).toBe(
    yaml(`
      - generic [ref=e1]:
        - textbox "First input" [ref=e2]
        - textbox "Second input" [active] [ref=e3]`),
  );
});

test("what a script types into a control shows as its content", async () => {
  await setContent('<input aria-label="Name"><input type=checkbox aria-label="Agree">');
  await evaluate(`document.querySelector("input").value = "Ada"; document.querySelectorAll("input")[1].checked = true`);
  expect(await snapshot()).toBe(
    yaml(`
      - generic [active] [ref=e1]:
        - textbox "Name" [ref=e2]: Ada
        - checkbox "Agree" [checked] [ref=e3]`),
  );
});

test("a new document numbers its refs from the start, a fragment does not", async () => {
  const server = await serveFixture("agent-snapshot");
  try {
    const url = `${server.origin}/refs.html`;
    await kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
    await evaluate(`document.body.insertAdjacentHTML("beforeend", "<button>Added</button>")`);
    expect(await snapshot()).toContain('- button "Added" [ref=e5]');

    await evaluate(`location.hash = "#there"`);
    expect(await snapshot()).toContain('- button "Added" [ref=e5]');

    await kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
    expect(await snapshot()).toBe(
      yaml(`
        - generic [active] [ref=e1]:
          - button "Save" [ref=e2]
          - button "Discard" [ref=e3]
          - button "Help" [ref=e4]`),
    );
  } finally {
    await server.stop();
  }
});

test("an unknown context is no such frame", async () => {
  await expect(kasumi.bidi.send("kasumi:agent.snapshot", { context: "nope" })).rejects.toThrow(
    "no such frame",
  );
  await expect(kasumi.bidi.send("kasumi:agent.snapshot", {})).rejects.toThrow("invalid argument");
  await expect(kasumi.bidi.send("kasumi:agent.nope", { context })).rejects.toThrow("unknown command");
});

test("refs and names survive shared, hidden and cyclic references and mixed boxes", async () => {
  await setContent(`
    <style>.label::before {content:"New "}</style>
    <span id="shared" hidden>  Shared   name </span><span id="shared" hidden>Wrong</span>
    <span id="other" hidden>Other</span>
    <button aria-labelledby="other shared other">Ignored</button>
    <button aria-labelledby="shared other">Ignored</button>
    <button id="a" aria-labelledby="b">First</button><button id="b" aria-labelledby="a">Second</button>
    <label for="f">Your name</label><input id="f">
    <div style="display:contents"><a href="#go"><span class="label">York</span></a></div>
    <table><tr><td><button aria-label="Pick">Pick</button></td></tr></table>
    <button style="position:absolute">Floating</button><button hidden>Hidden</button>
    <button style="pointer-events:none">Disabled pointer</button>
    <img alt="Map" width="20" height="20"><svg role="img" aria-label="Icon" width="10" height="10"></svg>
  `);
  const first = await snapshot();
  expect(first).toBe(yaml(`
    - generic [active] [ref=e1]:
      - button "Other Shared name" [ref=e2]: Ignored
      - button "Shared name Other" [ref=e3]: Ignored
      - button "Second" [ref=e4]: First
      - button "First" [ref=e5]: Second
      - text: Your name
      - textbox "Your name" [ref=e6]
      - link "New York" [ref=e8] [cursor=pointer]:
        - /url: "#go"
      - table [ref=e9]:
        - rowgroup [ref=e10]:
          - row [ref=e11]:
            - cell [ref=e12]:
              - button "Pick" [ref=e13]
      - button "Floating" [ref=e14]
      - button "Disabled pointer"
      - img "Map" [ref=e15]
      - img "Icon"`));
  const { data } = await kasumi.bidi.send("browsingContext.captureScreenshot", { context });
  expect(data).toStartWith("iVBOR");
  expect(await snapshot()).toBe(first);
  await evaluate(`document.querySelector("td button").onclick = () => document.title = "picked"`);
  const { nodes } = await kasumi.bidi.send("browsingContext.locateNodes", {
    context, locator: { type: "css", value: "td button" },
  });
  await click(kasumi.bidi, context, nodes[0]);
  const { result } = await kasumi.bidi.send("script.evaluate", {
    target: { context }, expression: "document.title", awaitPromise: false,
  });
  expect(result.value).toBe("picked");
});

test("cascade order and relative sizes survive custom properties and font shorthands", async () => {
  await setContent(`<style>
    @layer base, top;
    @layer base { .x { color:red!important; font: bold 12px/2 serif } }
    @layer top { .x { color:blue!important; font: normal 20px/1.5 sans-serif } }
    .x { --gap: 2em; padding-left:1em; padding-left:var(--gap) }
    .x span { font-size:50%; color:inherit; margin-left:initial }
    .x::before { content:"Go " }
  </style><a href="#" class="x"><span>now</span></a>`);
  const { result } = await kasumi.bidi.send("script.evaluate", {
    target: { context }, awaitPromise: false,
    expression: `(() => {
      const a = getComputedStyle(document.querySelector("a"));
      const s = getComputedStyle(document.querySelector("span"));
      return [a.color, a.fontSize, a.paddingLeft, s.fontSize, s.color, s.marginLeft].join("|");
    })()`,
  });
  expect(result.value).toBe("rgb(255, 0, 0)|20px|40px|10px|rgb(255, 0, 0)|0px");
  expect(await snapshot()).toContain('link "Go now"');
});
