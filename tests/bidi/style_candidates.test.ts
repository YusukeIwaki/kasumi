import { expect, test } from "bun:test";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

test("ancestor pruning preserves matches across mutations and sibling combinators", async () => {
  const server = await serveFixture("css-large-sheet");
  async function sample(mode: string) {
    const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: mode });
    const { bidi } = app;
    try {
      const { context } = await bidi.send("browsingContext.create", { type: "tab" });
      await bidi.send("browsingContext.navigate", { context, url: server.origin + "/selectors", wait: "complete" });
      const snapshots = [];
      for (const change of ["", "group.className = 'missing'", "group.id = 'renamed'",
                            "side.appendChild(group)", "group.className = 'present'"]) {
        if (change) {
          const result = await bidi.send("script.evaluate", { target: { context }, awaitPromise: false,
            expression: `(() => { const group = document.querySelector('section');
              const side = document.querySelector('aside'); ${change}; })()` });
          expect(result.type).toBe("success");
        }
        const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
        snapshots.push(snapshot);
      }
      await bidi.send("browsingContext.close", { context });
      await app.waitForStderr(/^style drop /);
      const stats = app.stderrLines().filter(line => line.startsWith("style compute ")).map(line =>
        Object.fromEntries(line.split(" ").slice(2).map(pair => {
          const [key, value] = pair.split("=");
          return [key!, Number(value)];
        })));
      return { snapshots, stats };
    } finally {
      await app.close();
    }
  }
  try {
    const filtered = await sample("on");
    const full = await sample("unfiltered");
    expect(filtered.snapshots).toEqual(full.snapshots);
    expect(new Set(filtered.snapshots).size).toBe(5);
    expect(filtered.stats).toHaveLength(5);
    expect(full.stats).toHaveLength(5);
    for (const [i, row] of filtered.stats.entries()) {
      const all = full.stats[i]!;
      expect(all.excluded).toBe(0);
      expect(row.candidates).toBe(all.candidates);
      expect(row.excluded).toBeGreaterThan(0);
      expect(row.tested!).toBeLessThan(all.tested! / 2);
      expect(row.matched).toBe(all.matched);
    }
  } finally {
    await server.stop();
  }
}, 20000);
