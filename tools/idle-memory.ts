// Linux: KASUMI_BIN=target/release/kasumi bun tools/idle-memory.ts [tabs] [rounds] [idle-ms]
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const count = Number(process.argv[2] ?? 300);
const rounds = Number(process.argv[3] ?? 2);
const idle = Number(process.argv[4] ?? 3000);
if (![count, rounds].every(n => Number.isSafeInteger(n) && n > 0) || !Number.isFinite(idle) || idle < 0) {
  throw new Error("Expected positive tab/round counts and a nonnegative idle time");
}
const server = await serveFixture("css-large-sheet");
const app = await launchWithSession();
const { bidi } = app;
async function minorFaults() {
  const stat = await Bun.file(`/proc/${app.pid}/stat`).text();
  // Field 10, counting from field 3 after the parenthesized command name.
  return Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[7]);
}
async function rss() {
  const status = await Bun.file(`/proc/${app.pid}/smaps_rollup`).text();
  return Number(status.match(/^Rss:\s+(\d+)/m)![1]) / 1024;
}
try {
  for (let round = 1; round <= rounds; round++) {
    const contexts: string[] = [];
    const before = await minorFaults();
    const start = performance.now();
    for (let i = 0; i < count; i++) {
      const { context } = await bidi.send("browsingContext.create", { type: "tab" });
      contexts.push(context);
    }
    const opened = performance.now();
    for (const context of contexts) {
      await bidi.send("browsingContext.navigate", { context, url: server.origin + "/first", wait: "complete" });
      const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
      if (!snapshot.includes("Continue")) throw new Error("Missing link");
    }
    const loaded = performance.now();
    const faults = (await minorFaults()) - before;
    const loadedMiB = await rss();
    const closing = performance.now();
    for (const context of contexts) await bidi.send("browsingContext.close", { context });
    const closed = performance.now();
    const samples: Record<string, number> = {};
    for (const delay of new Set([100, 900, 1500, idle])) {
      if (delay > idle) continue;
      await Bun.sleep(Math.max(0, delay - (performance.now() - closed)));
      samples[delay] = await rss();
    }
    console.log(JSON.stringify({
      round, count, createMs: opened - start, loadMs: loaded - opened,
      closeMs: closed - closing, faults, loadedMiB, rssMiB: samples,
    }));
  }
} finally {
  await app.close();
  await server.stop();
}
