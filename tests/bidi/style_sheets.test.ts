import { expect, test } from "bun:test";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

// What the engine parsed while the page changed its sheets `rounds` times each way.
async function changeSheets(rounds: number) {
  const server = await serveFixture("css-sheet-changes");
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?rounds=${rounds}`, wait: "complete" });
    const { result } = await bidi.send("script.evaluate", {
      target: { context }, awaitPromise: false,
      expression: "[...document.querySelectorAll('#log li')].map(item => item.textContent).join('\\n')",
    });
    // "style parsed external|text|more <bytes parsed> <rules the sheet has now>"
    const parsed = app.stderrLines()
      .map(line => /^style parsed (external|text|more) (\d+) (\d+)$/.exec(line))
      .filter(match => match !== null)
      .map(match => ({ what: match[1]!, bytes: Number(match[2]), rules: Number(match[3]) }));
    const of = (what: string) => parsed.filter(line => line.what === what);
    return {
      log: result.value as string,
      // One line for each time an external sheet is parsed, as before.
      external: app.stderrLines().filter(line => line.startsWith("style parse ")).length,
      externalRules: of("external").map(line => line.rules).sort((a, b) => a - b),
      texts: of("text").length,
      more: of("more").length,
      bytes: parsed.reduce((sum, line) => sum + line.bytes, 0),
      collected: app.stderrLines().filter(line => line.startsWith("style drop ")).length,
    };
  } finally {
    await app.close();
    await server.stop();
  }
}

test("a sheet is parsed again only when its text changes, and a rule added at its end is parsed alone", async () => {
  const [few, many] = await Promise.all([changeSheets(20), changeSheets(80)]);
  const fixed = (await (await fetch((await serveOnce()).origin + "/fixed.css")).text()).length;
  for (const [rounds, run] of [[20, few], [80, many]] as const) {
    // The sheets were collected again for every change the page read back.
    expect(run.collected).toBeGreaterThan(rounds * 3);
    // The three external sheets are parsed once each, whatever else changes.
    expect(run.external).toBe(3);
    expect(run.externalRules).toEqual([1, 2, 1001]);
    // A rule added at the end of a sheet is parsed alone: those of the first
    // sheet and the one that comes and goes in the second, but for the first
    // rule a script adds to each (the whole sheet goes to the engine then).
    // A sheet that is turned on again is text after its empty text.
    expect(run.more).toBe((rounds - 1) * 2 + 1);
    // The whole text of a sheet is parsed when it is first seen (two style
    // elements, and one the script adds), when a rule is deleted from it,
    // when it is written anew, and when it is turned off and on.
    expect(run.texts).toBeGreaterThanOrEqual(rounds + 3);
    expect(run.texts).toBeLessThan(rounds + 12);
  }
  // What is parsed besides the fixed sheet grows with the number of changes,
  // and stays far below parsing that sheet for each of them.
  expect(few.bytes).toBeLessThan(fixed * 2);
  expect(many.bytes - fixed).toBeLessThan((few.bytes - fixed) * 6);
});

async function serveOnce() {
  const server = await serveFixture("css-sheet-changes");
  setTimeout(() => server.stop(), 2000);
  return server;
}

test("the order of sheets, layers and imports stays while sheets change", async () => {
  const { log } = await changeSheets(20);
  const lines = Object.fromEntries(log.split("\n").map(line => [line.slice(0, line.indexOf(": ")), JSON.parse(line.slice(line.indexOf(": ") + 2))]));
  // plain, second, layered, imported, fixed, added, grown, toggle
  expect(lines["at first"]).toEqual(["2px 0px block", "2px 0px block", "3px 1px block", "5px 4px block", "100px 7px block", "0px 0px block", "0px 0px block", "0px 0px block"]);
  expect(lines["style added"]).toEqual(["2px 0px block", "2px 0px block", "3px 6px block", "5px 4px block", "100px 7px block", "11px 0px block", "0px 0px block", "0px 0px block"]);
  expect(lines["rules added"]).toEqual([true, "1px 0px block", true, "2px 0px block"]);
  expect(lines["rule added and deleted"]).toEqual(["0px 0px none", "0px 0px block", true, 2]);
  expect(lines["style rewritten"]).toEqual([1, "1px 0px block", "22px 0px block", "3px 6px block", "5px 4px block", "100px 7px block", "11px 0px block", "20px 0px block", "0px 0px block"]);
  expect(lines["style removed"]).toEqual(["1px 0px block", "22px 0px block", "3px 1px block", "5px 4px block", "100px 7px block", "0px 0px block", "20px 0px block", "0px 0px block"]);
  expect(lines["disabled"]).toEqual(["0px 0px block", "22px 0px block", "9px 1px block", "5px 4px block", "100px 7px block", "0px 0px block", "0px 0px block", "0px 0px block"]);
  expect(lines["enabled"]).toEqual(lines["style removed"]);
  expect(lines["media print"]).toEqual(["1px 0px block", "0px 0px block", "3px 1px block", "5px 4px block", "100px 7px block", "0px 0px block", "20px 0px block", "0px 0px block"]);
  expect(lines["media screen"]).toEqual(lines["style removed"]);
});

test("a sheet that arrives late takes its place, and a sheet at the same address is read again in the next document", async () => {
  const server = await serveFixture("css-sheet-changes");
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/", wait: "complete" });
    const { result } = await bidi.send("script.evaluate", { target: { context }, awaitPromise: true,
      expression: `(async () => {
        const computed = (name) => {
          const style = getComputedStyle(document.querySelector("." + name));
          return [style.marginLeft, style.paddingTop, style.display].join(" ");
        };
        const read = () => ["layered", "fixed"].map(computed).concat(getComputedStyle(document.querySelector("h1")).marginLeft);
        const values = [read()];
        const link = document.createElement("link");
        link.rel = "stylesheet";
        link.href = "/late.css";
        document.querySelector("h1").className = "late";
        // Before the sheets of the style elements: its layered rule is in a
        // layer that loses to theirs, and its own layer order does not change.
        document.head.insertBefore(link, document.getElementById("first"));
        values.push(read());
        await new Promise(resolve => link.onload = resolve);
        values.push(read());
        link.remove();
        values.push(read());
        return JSON.stringify(values);
      })()` });
    expect(JSON.parse(result.value as string)).toEqual([
      ["3px 1px block", "100px 7px block", "0px"],
      ["3px 1px block", "100px 7px block", "0px"],
      ["3px 30px block", "100px 7px block", "33px"],
      ["3px 1px block", "100px 7px block", "0px"],
    ]);
    // The late sheet is one more to parse: the others are not parsed for it.
    expect(app.stderrLines().filter(line => line.startsWith("style parse "))).toHaveLength(4);

    for (const padding of ["1px", "2px"]) {
      await bidi.send("browsingContext.navigate", { context, url: server.origin + "/changing", wait: "complete" });
      const { result } = await bidi.send("script.evaluate", { target: { context }, awaitPromise: false,
        expression: "getComputedStyle(document.querySelector('.plain')).paddingTop" });
      expect(result.value).toBe(padding);
    }
  } finally {
    await app.close();
    await server.stop();
  }
});
