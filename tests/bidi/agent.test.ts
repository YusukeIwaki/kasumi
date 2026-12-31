// kasumi:agent.snapshot: the snapshot of a page for an agent, in the form
// of Playwright's ariaSnapshot (mode "ai").
//
// What a page looks like in it is compared with Playwright's own output in
// the goldens (tests/golden). Here: what changes from one snapshot to the
// next. The cases follow Playwright's unit tests of the same
// (tests/page/page-aria-snapshot-ai.spec.ts), and so do the expected texts.

import { afterEach, beforeEach, expect, test } from "bun:test";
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
