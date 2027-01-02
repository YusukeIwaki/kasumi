// Measures memory and time with many browsing contexts open at once.
//
//   cargo build --release && bun tools/many-contexts.ts [count] [fixture] [path]
//
// The binary is KASUMI_BIN, or target/release/kasumi. On macOS, sign it first
// (tools/sign-macos.sh): JavaScriptCore does not compile scripts otherwise.
// Running 300 contexts in parallel is a product goal;
// this is how to see where it stands.

import { BidiClient } from "../tests/support/bidi";
import { serveFixture } from "../tests/support/server";

const count = Number(process.argv[2] ?? 300);
const fixture = process.argv[3] ?? "portal-news";
const page = process.argv[4] ?? "/";
const binary = process.env.KASUMI_BIN ?? "target/release/kasumi";
const child = Bun.spawn([binary, "--port", "0"], {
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
/** The resident set size in MB: from /proc on Linux, from ps elsewhere. */
const rss = async () => {
  if (process.platform === "linux") {
    const status = await Bun.file(`/proc/${child.pid}/status`).text();
    return Number(status.match(/VmRSS:\s+(\d+)/)![1]) / 1024;
  }
  const ps = Bun.spawn(["ps", "-o", "rss=", "-p", String(child.pid)], { stdout: "pipe" });
  return Number(await new Response(ps.stdout).text()) / 1024;
};
const report = async (label: string, started?: number) => {
  const time =
    started === undefined ? "" : `  ${((performance.now() - started) / count).toFixed(2)} ms each`;
  console.log(`${label.padEnd(34)} ${(await rss()).toFixed(0).padStart(5)} MB${time}`);
};

const server = await serveFixture(fixture);
await report("started");
const contexts: string[] = [];
let started = performance.now();
for (let i = 0; i < count; i++) {
  contexts.push((await bidi.send("browsingContext.create", { type: "tab" })).context);
}
await report(`${count} empty contexts`, started);
for (let round = 1; round <= 3; round++) {
  started = performance.now();
  const path = round % 2 || fixture !== "portal-news" ? page : "/news/2";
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
// The accessibility tree takes no layout. A layout of each, of the page that
// was asked for: its display list stays with the context.
if (page !== "/") {
  for (const context of contexts) {
    await bidi.send("browsingContext.navigate", { context, url: server.origin + page, wait: "complete" });
  }
  await report("all navigated again");
}
started = performance.now();
for (const context of contexts) {
  await bidi.send("script.evaluate", {
    target: { context },
    expression: "document.documentElement.getBoundingClientRect().height",
    awaitPromise: false,
  });
}
await report("layout of each", started);
// A document that changes after it was laid out keeps, from its second
// layout on, what the next layout is made from (#241): the tree of its boxes.
for (let round = 1; round <= 3; round++) {
  started = performance.now();
  for (const context of contexts) {
    await bidi.send("script.evaluate", {
      target: { context },
      expression: `document.body.append(document.createElement("p")), document.documentElement.getBoundingClientRect().height`,
      awaitPromise: false,
    });
  }
  await report(`a change and a layout of each (${round})`, started);
}

bidi.close();
child.kill();
await server.stop();
