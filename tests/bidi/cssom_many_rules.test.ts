import { expect, test } from "bun:test";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

// What the prelude told the engine about the sheet while the page added `count` rules.
async function addRules(count: number) {
  const server = await serveFixture("cssom-many-rules");
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?count=${count}`, wait: "complete" });
    const { result } = await bidi.send("script.evaluate", {
      target: { context }, awaitPromise: false,
      expression: "[...document.querySelectorAll('#log li')].map(item => item.textContent).join('\\n')",
    });
    // "style sheet set|append <bytes> <rules serialized since the last line>"
    const told = app.stderrLines()
      .map(line => /^style sheet (set|append) (\d+) (\d+)$/.exec(line))
      .filter(match => match !== null)
      .map(match => ({ how: match[1]!, bytes: Number(match[2]), serialized: Number(match[3]) }));
    const sum = (values: number[]) => values.reduce((a, b) => a + b, 0);
    return {
      log: result.value as string,
      sets: told.filter(line => line.how === "set").length,
      appends: told.filter(line => line.how === "append").length,
      appended: sum(told.filter(line => line.how === "append").map(line => line.bytes)),
      serialized: sum(told.map(line => line.serialized)),
    };
  } finally {
    await app.close();
    await server.stop();
  }
}

test("rules added at the end are told to the engine alone, and the rules before them are not serialized again", async () => {
  const [small, middle, large] = await Promise.all([addRules(100), addRules(200), addRules(400)]);
  for (const [count, run] of [[100, small], [200, middle], [400, large]] as const) {
    // Of the count + 2 rules added to the sheet, the first goes with the whole
    // sheet, as do the one added while the sheet is off and the one added at
    // the start. The rest go alone.
    expect(run.appends).toBe(count - 1);
    // A rule is serialized once when it is added (one more is added inside a
    // media rule), and again only when a script changes its declarations
    // (four times on this page).
    expect(run.serialized).toBe(count + 2 + 1 + 4);
  }
  // The whole sheet goes to the engine only for the changes in the middle of
  // the page, however many rules are added after them.
  expect(small.sets).toBeLessThan(20);
  expect(middle.sets).toBe(small.sets);
  expect(large.sets).toBe(small.sets);
  // What is told for the added rules grows with their number, not its square.
  expect(large.appended).toBeLessThan(small.appended * 5);
});

test("changes to rules among many take effect at once", async () => {
  const { log } = await addRules(100);
  const lines = Object.fromEntries(log.split("\n").map(line => [line.slice(0, line.indexOf(": ")), line.slice(line.indexOf(": ") + 2)]));
  expect(lines["added"]).toContain('".r1:hover { margin-left: 1px; }"');
  expect(lines["added"]).toContain('".r3 { margin-left: 13px; }"');
  expect(JSON.parse(lines["computed"]!)).toEqual(["block 10px 2px", "block 13px 0px", "block 14px 2px", "block 16px 0px", "block 18px 2px"]);
  expect(JSON.parse(lines["selectorText"]!)).toEqual([".other { margin-left: 18px; padding-top: 2px; }", ".other", "block 18px 2px"]);
  expect(JSON.parse(lines["selectorText back"]!)).toEqual([".r8 { margin-left: 18px; padding-top: 2px; }", "block 18px 2px"]);
  expect(JSON.parse(lines["setProperty"]!)).toEqual([".r4 { margin-left: 44px; padding-top: 2px; }", "block 44px 2px"]);
  expect(JSON.parse(lines["removeProperty"]!)).toEqual([".r4 { margin-left: 44px; }", "block 44px 0px"]);
  expect(JSON.parse(lines["style.cssText"]!)).toEqual([".r4 { padding-top: 7px; margin-left: 3px; }", 2, "block 3px 7px"]);
  expect(JSON.parse(lines["in a media rule"]!)).toEqual(["@media (min-width: 100px) {\n  .r6 { margin-left: 66px; }\n}", "block 66px 0px"]);
  expect(JSON.parse(lines["inserted in a media rule"]!)).toEqual([2, "block 66px 6px"]);
  expect(JSON.parse(lines["deleted from a media rule"]!)).toEqual(["@media (min-width: 100px) {\n  .r6 { padding-top: 6px; }\n}", "block 0px 6px"]);
  expect(JSON.parse(lines["deleteRule"]!)).toEqual([true, ".r4 { padding-top: 7px; margin-left: 3px; }", "block 0px 0px", "block 3px 7px"]);
  expect(JSON.parse(lines["disabled"]!)).toEqual([true, true, "block 0px 0px", "block 0px 0px"]);
  expect(JSON.parse(lines["enabled"]!)).toEqual(["block 10px 2px", "block 3px 7px", "block 0px 6px"]);
  expect(JSON.parse(lines["inserted first"]!)).toEqual([".r0 { padding-top: 9px; }", ".r0 { margin-left: 10px; padding-top: 2px; }", "block 10px 2px"]);
  expect(JSON.parse(lines["all"]!)).toEqual([true, ".last { margin-left: 5px; padding-top: 5px; }", true, "block 5px 5px", "block 10px 2px", "block 3px 7px"]);
});
