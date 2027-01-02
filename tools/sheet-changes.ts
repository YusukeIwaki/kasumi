// Style sheets that change one at a time (#239): how often the engine parses
// the sheets of a document whose scripts add, change and remove sheets, how
// long the page takes, and the memory of many contexts that did it.
//
//   cargo build --release --features kasumi-engine/style-trace
//   KASUMI_BIN=target/release/kasumi bun tools/sheet-changes.ts [contexts]
//
// The counts need the feature (or a debug build). The times are taken with
// the trace off. On macOS, sign the binary first (tools/sign-macos.sh).
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const contexts = Number(process.argv[2] ?? 300);
const server = await serveFixture("css-sheet-changes");
const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]!;
const load = async (rounds: number, trace: boolean) => {
  const app = await launchWithSession({}, trace ? { KASUMI_STYLE_TRACE: "on" } : {});
  try {
    const { context } = await app.bidi.send("browsingContext.create", { type: "tab" });
    const started = performance.now();
    await app.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?rounds=${rounds}`, wait: "complete" });
    return { ms: performance.now() - started, lines: app.stderrLines() };
  } finally {
    await app.close();
  }
};
try {
  for (const rounds of [20, 80, 320]) {
    const times: number[] = [];
    for (let i = 0; i < 9; i++) times.push((await load(rounds, false)).ms);
    const { lines } = await load(rounds, true);
    const parsed = lines.map(line => /^style parsed (external|text|more) (\d+) (\d+)$/.exec(line)).filter(match => match !== null);
    console.log(JSON.stringify({
      rounds, ms: Number(median(times).toFixed(1)),
      // Each time the sheets of the document were collected anew.
      collected: lines.filter(line => line.startsWith("style drop ")).length,
      externalParses: lines.filter(line => line.startsWith("style parse ")).length,
      // Builds before #239 do not say what else they parse.
      parses: parsed.length, parsedBytes: parsed.reduce((sum, match) => sum + Number(match[2]), 0),
    }));
  }
  const app = await launchWithSession();
  const rss = () => Number(Bun.spawnSync(["ps", "-o", "rss=", "-p", String(app.pid)]).stdout.toString().trim()) / 1024;
  try {
    const opened: string[] = [];
    for (let i = 0; i < contexts; i++) opened.push((await app.bidi.send("browsingContext.create", { type: "tab" })).context);
    const empty = rss();
    const started = performance.now();
    for (const context of opened) {
      await app.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?rounds=80`, wait: "complete" });
    }
    const ms = (performance.now() - started) / contexts;
    console.log(JSON.stringify({ contexts, emptyMiB: Math.round(empty), loadedMiB: Math.round(rss()), msEach: Number(ms.toFixed(2)) }));
  } finally {
    await app.close();
  }
} finally {
  await server.stop();
}
