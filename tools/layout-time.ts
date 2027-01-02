// Measures the layout of a page: how often boxes are laid out, and how long
// one layout takes. The numbers come from the trace of a style-trace build.
//
//   cargo build --release --features kasumi-engine/style-trace
//   sh tools/sign-macos.sh target/release/kasumi
//   bun tools/layout-time.ts [binary] [fixture] [path] [rounds]

import { launch } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const binary = process.argv[2] ?? "target/release/kasumi";
const fixture = process.argv[3] ?? "layout-flex-nested";
const path = process.argv[4] ?? "/";
const rounds = Number(process.argv[5] ?? 30);

const server = await serveFixture(fixture);
const app = await launch({ KASUMI_STYLE_TRACE: "on" }, binary);
const { bidi } = app;
await bidi.send("session.new", { capabilities: {} });
const { context } = await bidi.send("browsingContext.create", { type: "tab" });
await bidi.send("browsingContext.navigate", { context, url: server.origin + path, wait: "complete" });
// Each round changes a style that nothing depends on and asks for a size,
// which lays the document out again.
for (let round = 0; round < rounds; round++) {
  await bidi.send("script.evaluate", {
    target: { context },
    expression: `document.body.style.outlineColor = "${round % 2 ? "red" : "blue"}"; document.body.offsetHeight`,
    awaitPromise: false,
  });
}
const rss = Number((await Bun.$`ps -o rss= -p ${app.pid}`.text()).trim());
await bidi.send("browsingContext.close", { context });
await app.waitForStderr(/^style drop /);
const layouts = app.stderrLines().flatMap((line) => {
  const match = line.match(/^style layout us=(\d+) passes=(\d+) reused=(\d+) kept=(\d+)/);
  return match ? [{ us: Number(match[1]), passes: Number(match[2]), reused: Number(match[3]), kept: Number(match[4]) }] : [];
});
await app.close();
await server.stop();

const quantile = (values: number[], q: number) => values[Math.min(values.length - 1, Math.floor(values.length * q))]!;
const times = layouts.map((layout) => layout.us / 1000).sort((a, b) => a - b);
const last = layouts.at(-1);
console.log(`layouts ${layouts.length}`);
console.log(`passes  ${last?.passes} (boxes laid out in the last layout, counting each time)`);
console.log(`reused  ${last?.reused} (flex items taken from an earlier pass)`);
console.log(`kept    ${last?.kept} (rectangles held for reuse, at most at a time)`);
console.log(
  `time    ${quantile(times, 0.5).toFixed(2)} ms [${quantile(times, 0.25).toFixed(2)}, ${quantile(times, 0.75).toFixed(2)}]`,
);
console.log(`rss     ${(rss / 1024).toFixed(1)} MB (of the process, after the last layout)`);
process.exit(0);
