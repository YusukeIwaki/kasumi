// Measures what a check of the observers takes in a document with many
// targets (fixtures/js-observe-many): the links and the cards of `count`
// entries, observed by two IntersectionObservers and a ResizeObserver.
//
//   cargo build --release && sh tools/sign-macos.sh target/release/kasumi
//   bun tools/observe-time.ts [binary] [count] [rounds] [fixed: 1 | 0]
//
// With a style-trace build (--features kasumi-engine/style-trace), it also
// says how many rectangles and nodes the lookups of a check went over.

import { waitFor } from "../tests/support/actions";
import { launch } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const binary = process.argv[2] ?? "target/release/kasumi";
const count = Number(process.argv[3] ?? 400);
const rounds = Number(process.argv[4] ?? 30);
const fixed = process.argv[5] !== "0";

const server = await serveFixture("js-observe-many");
const app = await launch({ KASUMI_STYLE_TRACE: "on" }, binary);
const { bidi } = app;
await bidi.send("session.new", { capabilities: {} });
const { context } = await bidi.send("browsingContext.create", { type: "tab" });
const url = `${server.origin}/?count=${count}${fixed ? "" : "&fixed=0"}`;
await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
const evaluate = async (expression: string, awaitPromise = false) =>
  (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise })).result.value;
await waitFor(async () => (JSON.parse(await evaluate("state()")).entries >= count * 2 ? true : undefined));

// A scroll does not change the layout, so a check after one is the lookups
// alone. The page is told of the scroll just before the check, and an
// observer that began last is told after every target has been looked up.
await evaluate(`
  globalThis.checks = [];
  let scrolled = 0;
  addEventListener("scroll", () => (scrolled = performance.now()));
  new IntersectionObserver(() => {
    if (scrolled) checks.push(performance.now() - scrolled);
    scrolled = 0;
  }).observe(document.querySelector("h1"));
  new ResizeObserver(() => globalThis.resized?.()).observe(document.getElementById("card-0"));
  0`);
for (let round = 0; round < rounds; round++) {
  await evaluate(`scrollTo(0, ${round % 2 ? 0 : 1e6})`);
  await waitFor(async () => ((await evaluate("checks.length")) > round ? true : undefined));
}
const scrolls: number[] = JSON.parse(await evaluate("JSON.stringify(checks)"));

// A change of the document: the styles, a new layout, and the check.
const changes: number[] = [];
for (let round = 0; round < rounds; round++) {
  const started = performance.now();
  await evaluate(
    `new Promise((resolve) => {
      globalThis.resized = resolve;
      document.getElementById("card-0").style.height = "${round % 2 ? 58 : 90}px";
    })`,
    true,
  );
  changes.push(performance.now() - started);
}
const rss = Number((await Bun.$`ps -o rss= -p ${app.pid}`.text()).trim());
const traced = app.stderrLines().flatMap((line) => {
  const match = line.match(/^layout lookups (\d+) steps (\d+)$/);
  return match ? [{ lookups: Number(match[1]), steps: Number(match[2]) }] : [];
});
await app.close();
await server.stop();

const summary = (values: number[]) => {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))]!.toFixed(2);
  return `${at(0.5)} ms [${at(0.25)}, ${at(0.75)}]`;
};
console.log(`entries ${count}, fixed bar ${fixed ? "yes" : "no"}, ${rounds} rounds`);
console.log(`check after a scroll   ${summary(scrolls)}`);
console.log(`change, layout, check  ${summary(changes)} (with the round trip of the command)`);
if (traced.length > 0) {
  const steps = traced.map((check) => check.steps).sort((a, b) => a - b);
  console.log(`lookups in a check     ${traced.at(-1)!.lookups}`);
  console.log(`steps in a check       ${steps[0]} to ${steps.at(-1)} (rectangles and nodes gone over)`);
}
console.log(`rss                    ${(rss / 1024).toFixed(1)} MB`);
process.exit(0);
