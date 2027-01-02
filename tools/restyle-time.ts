// Measures what a small change to a large document costs: a script changes
// the document and reads a box, over and over (#241).
//
//   cargo build --release --features kasumi-engine/style-trace
//   bun tools/restyle-time.ts [binary] [cards] [rounds]
//
// For each kind of change: the time of one change and read (the whole command
// divided by the rounds), and, if the binary writes the trace, how often the
// styles of the whole document were computed, how often they were brought up
// to date, how many elements that computed, how often the document was laid
// out and how often the layout of before was kept, how many boxes a round
// laid out, and the time inside the style computation and the layout. On
// macOS, sign the binary first. KASUMI_STYLE_TRACE=relayout in the
// environment: no layout is kept, as before the second stage of #241.

import { BidiClient } from "../tests/support/bidi";
import { serveFixture } from "../tests/support/server";

const binary = process.argv[2] ?? "target/release/kasumi";
const cards = Number(process.argv[3] ?? 100);
const rounds = Number(process.argv[4] ?? 200);

const child = Bun.spawn([binary, "--port", "0"], {
  stdout: "pipe",
  stderr: "pipe",
  env: { ...process.env, KASUMI_STYLE_TRACE: process.env.KASUMI_STYLE_TRACE ?? "on" },
});
const lines: string[] = [];
(async () => {
  let rest = "";
  for await (const chunk of child.stderr) {
    const parts = (rest + new TextDecoder().decode(chunk)).split("\n");
    rest = parts.pop()!;
    lines.push(...parts);
  }
})();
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
const server = await serveFixture("css-dom-changes");
const { context } = await bidi.send("browsingContext.create", { type: "tab" });
await bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?cards=${cards}`, wait: "complete" });
const evaluate = async (expression: string) =>
  (await bidi.send("script.evaluate", { target: { context }, expression, awaitPromise: false })).result.value;

// Each is run `rounds` times: `i` is the round.
const CHANGES: Record<string, string> = {
  "append a row, remove it": `const list = document.getElementById("list-40-0");
    if (i % 2) list.lastChild.remove(); else list.append(makeRow());
    list.getBoundingClientRect();`,
  "attribute of a leaf": `const label = document.querySelector("#list-40-1 .label");
    label.setAttribute("data-seen", i); label.getBoundingClientRect();`,
  "class of a card": `const card = document.getElementById("card-45");
    card.classList.toggle("open"); card.getBoundingClientRect();`,
  "text of a leaf": `const label = document.querySelector("#list-40-1 .label");
    label.firstChild.data = "Item " + i; label.getBoundingClientRect();`,
  "element for :has()": `const title = document.querySelector("#card-40 .title");
    if (i % 2) title.lastChild.remove(); else title.append(Object.assign(document.createElement("i"), { className: "flag" }));
    title.getBoundingClientRect();`,
  "class of body": `document.body.classList.toggle("wide"); document.body.getBoundingClientRect();`,
  // What follows leaves every box where it is, as the attribute of a leaf
  // and the class of a card do (the title of the next card turns red).
  "tree out of the document": `const list = document.getElementById("list-40-0");
    const made = document.createElement("div"); made.append(makeRow(), makeRow()); made.className = "list";
    list.getBoundingClientRect();`,
  "element into head": `const meta = document.createElement("meta"); meta.name = "seen"; meta.content = i;
    document.head.append(meta); document.body.getBoundingClientRect(); meta.remove();`,
  "title of the document": `document.title = "Round " + i; document.body.getBoundingClientRect();`,
};

const elements = await evaluate("document.body.getBoundingClientRect(), document.querySelectorAll('*').length");
console.log(`${binary}: ${elements} elements, ${rounds} rounds of each change`);
const number = (line: string, name: string) => Number(new RegExp(` ${name}=(\\d+)`).exec(line)?.[1] ?? 0);
const sum = (numbers: number[]) => numbers.reduce((total, n) => total + n, 0);
let mark = 0;
for (const [name, script] of Object.entries(CHANGES)) {
  const from = lines.length;
  const started = performance.now();
  await evaluate(`for (let i = 0; i < ${rounds}; i++) { ${script} } console.error("mark ${++mark}")`);
  const each = (performance.now() - started) / rounds;
  // The trace of the rounds is complete once the mark is there.
  while (!lines.some((line) => line.endsWith(`mark ${mark}`))) await Bun.sleep(5);
  const trace = lines.slice(from);
  const whole = trace.filter((line) => line.startsWith("style compute "));
  const partial = trace.filter((line) => line.startsWith("style partial "));
  const layouts = trace.filter((line) => line.startsWith("style layout "));
  const style = sum([...whole, ...partial].map((line) => number(line, "total_us"))) / rounds;
  const layout = sum(layouts.map((line) => number(line, "us"))) / rounds;
  const kept = layouts.filter((line) => line.startsWith("style layout kept ")).length;
  const boxes = sum(layouts.map((line) => number(line, "passes"))) / rounds;
  const restyled = sum(whole.map((line) => number(line, "elements"))) + sum(partial.map((line) => number(line, "restyled")));
  console.log(
    `${name.padEnd(26)} ${each.toFixed(2)} ms each | whole ${whole.length} partial ${partial.length}` +
      ` elements ${(restyled / rounds).toFixed(1)} | laid out ${layouts.length - kept} kept ${kept} boxes ${boxes.toFixed(0)}` +
      ` | style ${(style / 1000).toFixed(3)} ms layout ${(layout / 1000).toFixed(3)} ms`,
  );
}

await server.stop();
child.kill();
process.exit(0);
