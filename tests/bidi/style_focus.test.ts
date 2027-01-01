import { expect, test } from "bun:test";
import { click, locateByRole, type } from "../support/actions";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

for (const action of ["Tab", "click"]) {
  for (const sheet of ["plain", "dependent", "unrelated"]) {
    test(`${action} with ${sheet} focus rules reuses only unaffected styles`, async () => {
      const server = await serveFixture("css-large-sheet");
      const baseline = process.env.STYLE_BASELINE === "1";
      const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: baseline ? "full-state" : "keys" });
      const { bidi } = app;
      try {
        const { context } = await bidi.send("browsingContext.create", { type: "tab" });
        const url = server.origin + "/focus?" + sheet;
        await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
        const read = async () => {
          await bidi.send("script.evaluate", {
            target: { context }, expression: "document.body.offsetHeight", awaitPromise: false,
          });
          return (await bidi.send("kasumi:agent.snapshot", { context })).snapshot as string;
        };
        expect(await read()).toContain("Marker");
        const [first] = await locateByRole(bidi, context, "button", { name: "First" });
        await app.waitForStderr(/^style layout /);
        const start = performance.now();
        if (action === "Tab") await type(bidi, context, "\uE004");
        else await click(bidi, context, first!);
        const after = await read();
        const ms = performance.now() - start;
        expect(after).toContain('button "First" [active]');
        expect(after.includes("Marker")).toBe(sheet !== "dependent");
        const { root } = await bidi.send("kasumi:accessibility.getTree", { context });
        const focused = (node: Record<string, any>): boolean =>
          (node.name === "First" && node.properties?.focused) || node.children?.some(focused) || false;
        expect(focused(root)).toBe(true);
        await bidi.send("browsingContext.close", { context });
        await app.waitForStderr(/^style drop /);
        const count = (name: string) => app.stderrLines().filter(line => line.startsWith("style " + name + " ")).length;
        if (process.env.STYLE_REPORT) console.log(action, sheet, ms, count("compute"), count("layout"));
        const expected = baseline ? (action === "Tab" ? 2 : 4) : (sheet === "dependent" ? 2 : 1);
        expect(count("compute")).toBe(expected);
        expect(count("layout")).toBe(expected);
      } finally {
        await app.close();
        await server.stop();
      }
    });
  }
}
