// Shows how kasumi's DOM differs from Chromium's for a fixture page, as the
// serialized document, one tag per line. A debugging aid for the HTML parser:
// the accessibility tree does not show where a node ended up.
//
//   bun tools/dom-diff.ts <fixture> [page]
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { loadFixture } from "../tests/support/fixture";
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const [name, pageName] = process.argv.slice(2);
if (!name) {
  console.error("usage: bun tools/dom-diff.ts <fixture> [page]");
  process.exit(2);
}
const fixture = await loadFixture(name);
const page = fixture.pages.find((entry) => entry.name === (pageName ?? fixture.pages[0]!.name));
if (!page) throw new Error(`no page ${pageName} in ${name}`);

const EXPRESSION = "document.documentElement.outerHTML";
const lines = (html: string) => html.replaceAll("<", "\n<").split("\n");

const server = await serveFixture(name);
const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  args: ["--no-sandbox"],
});
const kasumi = await launchWithSession();
try {
  const tab = await browser.newPage();
  await tab.goto(server.origin + page.path, { waitUntil: "load" });
  const expected = lines((await tab.evaluate(EXPRESSION)) as string);

  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: server.origin + page.path,
    wait: "complete",
  });
  const { result } = await kasumi.bidi.send("script.evaluate", {
    expression: EXPRESSION,
    target: { context },
    awaitPromise: false,
  });
  const actual = lines(result.value);

  // A longest-common-subsequence diff: the documents are small.
  const table = Array.from({ length: expected.length + 1 }, () =>
    new Array<number>(actual.length + 1).fill(0),
  );
  for (let i = expected.length - 1; i >= 0; i--) {
    for (let j = actual.length - 1; j >= 0; j--) {
      table[i]![j] =
        expected[i] === actual[j]
          ? table[i + 1]![j + 1]! + 1
          : Math.max(table[i + 1]![j]!, table[i]![j + 1]!);
    }
  }
  let i = 0;
  let j = 0;
  let differences = 0;
  while (i < expected.length || j < actual.length) {
    if (i < expected.length && j < actual.length && expected[i] === actual[j]) {
      console.log(`  ${expected[i]}`);
      i++;
      j++;
    } else if (j >= actual.length || (i < expected.length && table[i + 1]![j]! >= table[i]![j + 1]!)) {
      console.log(`- ${expected[i++]}`);
      differences++;
    } else {
      console.log(`+ ${actual[j++]}`);
      differences++;
    }
  }
  console.log(`\n${differences} differing lines (- Chromium, + kasumi)`);
} finally {
  await kasumi.close();
  await browser.close();
  await server.stop();
}
