// Tells whether JavaScriptCore compiles scripts (JIT) in a kasumi binary, by
// timing a plain loop with and without JSC_useJIT=false.
//
//   bun tools/jit-check.ts [--require] [binary]
//
// The binary defaults to KASUMI_BIN, then target/release/kasumi. With
// --require, exits with 1 unless the loop is at least 3 times faster with the
// JIT. On macOS the binary has to be signed first: tools/sign-macos.sh.

import { launch } from "../tests/support/kasumi";

const args = process.argv.slice(2);
const require = args.includes("--require");
const binary =
  args.find((arg) => !arg.startsWith("--")) ?? process.env.KASUMI_BIN ?? "target/release/kasumi";

const LOOP = `(() => {
  const started = performance.now();
  let sum = 0;
  for (let i = 0; i < 3e7; i++) sum += i % 7;
  return performance.now() - started;
})()`;

/** The median of five runs of the loop, in milliseconds. */
async function time(env: Record<string, string>): Promise<number> {
  const kasumi = await launch(env, binary);
  try {
    await kasumi.bidi.send("session.new", { capabilities: {} });
    const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
    const times: number[] = [];
    for (let run = 0; run < 5; run++) {
      const { result } = await kasumi.bidi.send("script.evaluate", {
        expression: LOOP,
        target: { context },
        awaitPromise: false,
      });
      times.push(result.value);
    }
    return times.sort((a, b) => a - b)[2]!;
  } finally {
    await kasumi.close();
  }
}

const asBuilt = await time({});
const interpreted = await time({ JSC_useJIT: "false" });
const ratio = interpreted / asBuilt;
console.log(`${binary} (${process.platform} ${process.arch})`);
console.log(`as built          ${asBuilt.toFixed(1).padStart(7)} ms`);
console.log(`JSC_useJIT=false  ${interpreted.toFixed(1).padStart(7)} ms`);
console.log(`JIT: ${ratio >= 3 ? "on" : "off"} (${ratio.toFixed(1)} times)`);
if (require && ratio < 3) process.exit(1);
