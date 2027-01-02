import { expect, test } from "bun:test";
import { clickAndWaitForLoad } from "../support/actions";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

test("a pointer navigation reuses the first snapshot layout and computes a new one for the destination", async () => {
  const server = await serveFixture("css-large-sheet");
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("session.subscribe", { events: ["browsingContext.load"] });
    await bidi.send("browsingContext.navigate", {
      context, url: server.origin + "/forecast/list?click", wait: "complete",
    });
    const take = async () => (await bidi.send("kasumi:agent.snapshot", { context })).snapshot as string;
    const list = await take();
    expect(list.match(/- link /g)).toHaveLength(345);
    expect(list).toContain("City 0");
    const { nodes } = await bidi.send("browsingContext.locateNodes", {
      context, locator: { type: "css", value: "a" }, maxNodeCount: 1,
    });
    await clickAndWaitForLoad(bidi, context, nodes[0]);
    const table = await take();
    expect(table).toContain("Weekly forecast");
    expect(table).toContain("Day 149 forecast");
    expect(table.match(/- link /g)).toHaveLength(150);
    await bidi.send("browsingContext.close", { context });
    await app.waitForStderr(/^style drop /);
    expect(app.stderrLines().filter(line => line.startsWith("style compute "))).toHaveLength(2);
    expect(app.stderrLines()).toContainEqual(expect.stringMatching(/^style update .*changed=1 elements=2 /));
    expect(app.stderrLines()).toContainEqual(expect.stringMatching(/^style update .*changed=0 elements=0 /));
    expect(app.stderrLines().filter(line => line.startsWith("style layout "))).toHaveLength(2);
  } finally {
    await app.close();
    await server.stop();
  }
});
