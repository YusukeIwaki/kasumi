// "Open the decision on order 12, and close it again."
//
// A page whose dialogs are opened by buttons: a modal one with a form, a
// second modal one on top of it, and one that is not modal. Each step was
// checked against Chromium: it reaches the same tree as the page that
// starts in that state (?state=).

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { click, locateByRole, type, waitFor } from "../support/actions";
import type { Json } from "../support/bidi";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const ESCAPE = "\uE00C";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture("html-dialog");
  kasumi = await launchWithSession();
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});
beforeEach(async () => {
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
});
afterEach(() => kasumi.bidi.send("browsingContext.close", { context }));

async function evaluate(expression: string, awaitPromise = false): Promise<Json> {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise,
  });
  if (result.type !== "success") throw new Error(result.exceptionDetails.text);
  return result.result;
}

async function clickButton(name: string): Promise<void> {
  const [button] = await locateByRole(kasumi.bidi, context, "button", { name });
  if (!button) throw new Error(`no button "${name}" in the tree`);
  await click(kasumi.bidi, context, button);
}

/** Resolves once the page has logged this many events: close comes in a task of its own. */
async function logged(count: number): Promise<string[]> {
  return waitFor(async () => {
    const { value } = await evaluate(`[...document.querySelectorAll("#log li")].map((item) => item.textContent).join("|")`);
    const items = value === "" ? [] : value.split("|");
    return items.length >= count ? items : undefined;
  });
}

const FOCUSED_NOTE = `textbox "Note" focused`;

test("close() on a dialog that is not open does nothing, and the page stays", async () => {
  // The page itself does so while it loads.
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "index");
  const { value } = await evaluate(`(() => {
    const dialog = document.getElementById("decide");
    return [dialog.close(), dialog.requestClose(), dialog.open, document.querySelector("main p").textContent].join();
  })()`);
  expect(value).toBe(",,false,Order 12 is waiting for a decision.");
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "index");
});

test("a click opens the modal dialog, and Escape closes it", async () => {
  await clickButton("Decide");
  // Only the dialog is in the tree, and the focus is in it.
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "modal");
  expect(await locateByRole(kasumi.bidi, context, "button", { name: "Details" })).toEqual([]);

  await type(kasumi.bidi, context, ESCAPE);
  expect(await logged(2)).toEqual(["decide cancel", "decide close: "]);
  // The focus is back on the button that opened it.
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "cancelled");
});

test("what is typed goes into the dialog, and its form closes it with the button's value", async () => {
  await clickButton("Decide");
  await type(kasumi.bidi, context, "fine");
  expect((await evaluate(`document.getElementById("note").value`)).value).toBe("fine");

  await clickButton("Approve");
  expect(await logged(1)).toEqual(["decide close: approve"]);
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "approved");
  // The form went nowhere.
  expect((await evaluate("location.search")).value).toBe("");
});

test("a press outside the modal dialog does not reach what is there", async () => {
  await clickButton("Decide");
  const outside = await evaluate(`document.getElementById("show")`);
  await click(kasumi.bidi, context, outside);
  // The press was on the dialog's backdrop: the dialog has the focus now.
  const { value } = await evaluate(
    `[document.getElementById("details").open, document.getElementById("decide").open, document.activeElement.id].join()`,
  );
  expect(value).toBe("false,true,decide");
  // Nor can a script give the focus to what is outside.
  expect((await evaluate(`document.getElementById("show").focus(); document.activeElement.id`)).value).toBe("decide");
});

test("a second modal dialog goes on top, and Escape closes only that one", async () => {
  await clickButton("Decide");
  await clickButton("Reject");
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "nested");

  await type(kasumi.bidi, context, ESCAPE);
  // The first dialog is what is left, with the focus on the button that
  // opened the second. What the page logged is outside it.
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "modal", (golden) =>
    golden.replace(FOCUSED_NOTE, `textbox "Note"`).replace(`button "Reject"`, `button "Reject" focused`),
  );
  expect(await logged(2)).toEqual(["sure cancel", "sure close: "]);
});

test("a dialog that is not modal leaves the rest of the page in the tree", async () => {
  await clickButton("Details");
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "shown");

  // Escape is not for it.
  await type(kasumi.bidi, context, ESCAPE);
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "shown");

  await clickButton("Close details");
  expect(await logged(1)).toEqual(["details close: "]);
  await expectA11yToMatchGolden(kasumi.bidi, context, "html-dialog", "index", (golden) =>
    golden
      .replace(`button "Details"`, `button "Details" focused`)
      .replace(`  list "Events"\n`, `  list "Events"\n    listitem level=1\n      ListMarker "• "\n      StaticText "details close:"\n`),
  );
});

test("toggle and close are fired after the method has returned", async () => {
  // As in Chromium 161, where the order of close and toggle depends on when
  // the next frame comes: close is fired with the frame, toggle from a task.
  const { value } = await evaluate(
    `(async () => {
      const dialog = document.getElementById("sure");
      const seen = [];
      for (const type of ["beforetoggle", "toggle", "cancel", "close"]) {
        dialog.addEventListener(type, (event) => seen.push(type.endsWith("toggle") ? type + "(" + event.oldState + ">" + event.newState + ")" : type));
      }
      const settle = async () => {
        const count = seen.length;
        await new Promise((resolve) => setTimeout(resolve, 50));
        return seen.splice(0).map((event, index) => (index < count ? event : "+" + event)).sort().join(" ");
      };
      const results = [];
      dialog.showModal();
      results.push(await settle());
      dialog.close();
      results.push(await settle());
      dialog.showModal();
      dialog.requestClose();
      results.push(await settle());
      return results.join(" | ");
    })()`,
    true,
  );
  // "+": fired after the methods had returned.
  expect(value).toBe(
    [
      "+toggle(closed>open) beforetoggle(closed>open)",
      "+close +toggle(open>closed) beforetoggle(open>closed)",
      "+close +toggle(closed>closed) beforetoggle(closed>open) beforetoggle(open>closed) cancel",
    ].join(" | "),
  );
});
