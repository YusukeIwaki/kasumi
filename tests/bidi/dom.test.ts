import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { format } from "../support/a11y";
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
  await evaluate(`document.body.innerHTML = '<input id="code" pattern="[0-9]{3}" value="123" aria-label="Code">'`);
  const tree = async () => format((await kasumi.bidi.send("kasumi:accessibility.getTree", { context })).root);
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

// Interfaces are made on first use (docs/architecture.md), which must not show.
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

test("DOM exceptions carry their name", async () => {
  expect(
    await evaluate(
      "try { document.body.appendChild(document.documentElement) } catch (e) { e.name }",
    ),
  ).toBe("HierarchyRequestError");
});
