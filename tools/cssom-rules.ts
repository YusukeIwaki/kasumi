// Adding style rules one at a time (#237): what the prelude tells the engine,
// how long the page takes, and the memory of many contexts that did it.
//
//   cargo build --release
//   KASUMI_BIN=target/release/kasumi bun tools/cssom-rules.ts [contexts]
//
// The counts need a build with `--features kasumi-engine/style-trace` (or a
// debug build); time and memory are better read from a plain release build.
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const contexts = Number(process.argv[2] ?? 300);
const server = await serveFixture("cssom-many-rules");
const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]!;
try {
  for (const count of [100, 200, 400, 800, 1600]) {
    const times: number[] = [];
    let counts = {};
    for (let i = 0; i < 9; i++) {
      const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: "on" });
      try {
        const { context } = await app.bidi.send("browsingContext.create", { type: "tab" });
        const started = performance.now();
        await app.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?count=${count}`, wait: "complete" });
        times.push(performance.now() - started);
        const told = app.stderrLines().map(line => /^style sheet (set|append) (\d+) (\d+)$/.exec(line)).filter(match => match !== null);
        const sum = (how: string, at: number) => told.filter(match => match[1] === how).reduce((all, match) => all + Number(match[at]), 0);
        if (told.length) {
          counts = {
            sets: told.filter(match => match[1] === "set").length, setBytes: sum("set", 2),
            appends: told.filter(match => match[1] === "append").length, appendBytes: sum("append", 2),
            serialized: sum("set", 3) + sum("append", 3),
          };
        }
      } finally {
        await app.close();
      }
    }
    console.log(JSON.stringify({ count, ms: Number(median(times).toFixed(1)), ...counts }));
  }
  const app = await launchWithSession();
  const rss = () => Number(Bun.spawnSync(["ps", "-o", "rss=", "-p", String(app.pid)]).stdout.toString().trim()) / 1024;
  try {
    const opened: string[] = [];
    for (let i = 0; i < contexts; i++) opened.push((await app.bidi.send("browsingContext.create", { type: "tab" })).context);
    const empty = rss();
    const started = performance.now();
    for (const context of opened) {
      await app.bidi.send("browsingContext.navigate", { context, url: `${server.origin}/?count=400`, wait: "complete" });
    }
    const ms = (performance.now() - started) / contexts;
    console.log(JSON.stringify({ contexts, emptyMiB: Math.round(empty), loadedMiB: Math.round(rss()), msEach: Number(ms.toFixed(2)) }));
  } finally {
    await app.close();
  }
} finally {
  await server.stop();
}
