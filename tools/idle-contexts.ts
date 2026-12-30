// Measures what many open pages cost while nobody is using them: CPU time
// of the process and wake-ups of the engine thread, with every page polling on a 10 ms timer.
//
//   cargo build --release && bun tools/idle-contexts.ts [count]
//
// Linux only (reads /proc). The first window is taken while the documents
// still count as attended, the second once their timers are thinned out.

import { readdirSync } from "node:fs";
import { BidiClient } from "../tests/support/bidi";

const count = Number(process.argv[2] ?? 300);
const WINDOW = 5;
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

/** CPU seconds the process has used, and how often the engine thread has gone to sleep. */
async function usage(): Promise<{ cpu: number; wakeups: number }> {
  const stat = (await Bun.file(`/proc/${child.pid}/stat`).text()).split(") ")[1]!.split(" ");
  // utime and stime, in clock ticks of 10 ms.
  const cpu = (Number(stat[11]) + Number(stat[12])) / 100;
  let wakeups = 0;
  for (const thread of readdirSync(`/proc/${child.pid}/task`)) {
    const directory = `/proc/${child.pid}/task/${thread}`;
    if ((await Bun.file(`${directory}/comm`).text()).trim() !== "kasumi-engine") continue;
    const status = await Bun.file(`${directory}/status`).text();
    wakeups = Number(status.match(/^voluntary_ctxt_switches:\s+(\d+)/m)![1]);
  }
  return { cpu, wakeups };
}

async function measure(label: string): Promise<void> {
  const before = await usage();
  await Bun.sleep(WINDOW * 1000);
  const after = await usage();
  const cpu = (((after.cpu - before.cpu) / WINDOW) * 100).toFixed(1);
  const wakeups = Math.round((after.wakeups - before.wakeups) / WINDOW);
  console.log(
    `${label.padEnd(28)} ${cpu.padStart(6)} % CPU ${String(wakeups).padStart(7)} wake-ups/s`,
  );
}

const polling =
  "globalThis.polls = 0; setInterval(() => { polls++; document.title = String(polls); }, 10); 0";
for (let i = 0; i < count; i++) {
  const { context } = await bidi.send("browsingContext.create", { type: "tab" });
  await bidi.send("script.evaluate", {
    expression: polling,
    target: { context },
    awaitPromise: false,
  });
}
console.log(`${count} contexts, each polling every 10 ms`);
await measure("attended");
// Documents stay attended for 10 seconds after the last command for them.
await Bun.sleep(8000);
await measure("unattended");

bidi.close();
child.kill();
