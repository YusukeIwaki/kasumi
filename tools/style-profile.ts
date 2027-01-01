// Linux: cargo build --release --features kasumi-engine/style-trace
// KASUMI_BIN=target/release/kasumi bun tools/style-profile.ts
import { clickAndWaitForLoad, locateByRole } from "../tests/support/actions";
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const server = await serveFixture("css-large-sheet");
async function run(mode: string, count: number) {
  const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
  const { bidi } = app;
  const rss = async () => Number((await Bun.file(`/proc/${app.pid}/status`).text()).match(/VmRSS:\s+(\d+)/)![1]) / 1024;
  try {
    const contexts = [];
    await bidi.send("session.subscribe", { events: ["browsingContext.load"] });
    for (let i = 0; i < count; i++) {
      contexts.push((await bidi.send("browsingContext.create", { type: "tab" })).context);
    }
    const empty = await rss();
    const start = performance.now();
    for (const context of contexts) {
      const url = server.origin + "/first" + (mode === "blank" ? "?blank" : "");
      await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
      await bidi.send("kasumi:agent.snapshot", { context });
      if (mode === "click") {
        const [link] = await locateByRole(bidi, context, "link", { name: "Continue" });
        await clickAndWaitForLoad(bidi, context, link!);
        await bidi.send("kasumi:agent.snapshot", { context });
      }
    }
    const ms = performance.now() - start;
    const loaded = await rss();
    for (const context of contexts) await bidi.send("browsingContext.close", { context });
    await Bun.sleep(100);
    const closed = await rss();
    const drops = app.stderrLines().filter(line => line.startsWith("style drop ")).length;
    console.log(JSON.stringify({ mode, count, ms, empty, loaded, closed, drops }));
  } finally {
    await app.close();
  }
}
try {
  for (let i = 0; i < 5; i++) await run("click", 1);
  for (const mode of ["blank", "rules"]) await run(mode, 300);
} finally {
  await server.stop();
}
