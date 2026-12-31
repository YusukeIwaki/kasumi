// Measures how long the accessibility tree of a page with a large style sheet
// takes: the time is dominated by the style computation.
//
//   cargo build --release && bun tools/style-time.ts [binary] [fixture]

import { BidiClient } from "../tests/support/bidi";
import { serveFixture } from "../tests/support/server";

const binary = process.argv[2] ?? "target/release/kasumi";
const fixture = process.argv[3] ?? "css-large-sheet";
const child = Bun.spawn([binary, "--port", "0"], { stdout: "pipe", stderr: "ignore" });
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
const server = await serveFixture(fixture);
const { context } = await bidi.send("browsingContext.create", { type: "tab" });

let started = performance.now();
await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/`, wait: "complete" });
console.log(`navigate                 ${(performance.now() - started).toFixed(1)} ms`);

const time = async (label: string, method: string, rounds: number) => {
  const times: number[] = [];
  for (let i = 0; i < rounds; i++) {
    started = performance.now();
    await bidi.send(method, { context });
    times.push(performance.now() - started);
  }
  times.sort((a, b) => a - b);
  const median = times[Math.floor(times.length / 2)]!;
  console.log(`${label.padEnd(24)} ${median.toFixed(1)} ms (median of ${rounds})`);
};
await time("accessibility.getTree", "kasumi:accessibility.getTree", 9);
await time("captureScreenshot", "browsingContext.captureScreenshot", 5);

await server.stop();
child.kill();
process.exit(0);
