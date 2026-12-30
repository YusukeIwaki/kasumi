// Measures memory and time with many browsing contexts open at once.
//
//   cargo build --release && bun tools/many-contexts.ts [count]
//
// Linux only (reads /proc). Running 300 contexts in parallel is a product goal;
// this is how to see where it stands.

import { BidiClient } from "../tests/support/bidi";
import { serveFixture } from "../tests/support/server";

const count = Number(process.argv[2] ?? 300);
const child = Bun.spawn(["target/release/kasumi", "--port", "0"], {
  stdout: "pipe",
  stderr: "ignore",
});
let output = "";
let endpoint = "";
for await (const chunk of child.stdout) {
  output += new TextDecoder().decode(chunk);
  const match = output.match(/ws:\/\/\S+/);
  if (match) {
    endpoint = match[0];
    break;
  }
}
const bidi = await BidiClient.connect(endpoint);
await bidi.send("session.new", { capabilities: {} });
const rss = async () =>
  Number((await Bun.file(`/proc/${child.pid}/status`).text()).match(/VmRSS:\s+(\d+)/)![1]) / 1024;
const report = async (label: string, started?: number) => {
  const time =
    started === undefined ? "" : `  ${((performance.now() - started) / count).toFixed(2)} ms each`;
  console.log(`${label.padEnd(34)} ${(await rss()).toFixed(0).padStart(5)} MB${time}`);
};

const server = await serveFixture("portal-news");
await report("started");
const contexts: string[] = [];
let started = performance.now();
for (let i = 0; i < count; i++) {
  contexts.push((await bidi.send("browsingContext.create", { type: "tab" })).context);
}
await report(`${count} empty contexts`, started);
for (let round = 1; round <= 3; round++) {
  started = performance.now();
  const path = round % 2 ? "/" : "/news/2";
  for (const context of contexts) {
    await bidi.send("browsingContext.navigate", {
      context,
      url: server.origin + path,
      wait: "complete",
    });
  }
  await report(`all navigated (round ${round})`, started);
}
// What the event loop is for: every context loads at the same time.
started = performance.now();
await Promise.all(
  contexts.map((context) =>
    bidi.send("browsingContext.navigate", { context, url: server.origin, wait: "complete" }),
  ),
);
await report("all navigated at once", started);
started = performance.now();
for (const context of contexts) await bidi.send("kasumi:accessibility.getTree", { context });
await report("accessibility tree of each", started);

bidi.close();
child.kill();
await server.stop();
