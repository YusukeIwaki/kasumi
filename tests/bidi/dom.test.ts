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

test("DOM exceptions carry their name", async () => {
  expect(
    await evaluate(
      "try { document.body.appendChild(document.documentElement) } catch (e) { e.name }",
    ),
  ).toBe("HierarchyRequestError");
});
