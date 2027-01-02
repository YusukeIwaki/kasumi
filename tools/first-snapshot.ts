// Linux: bun tools/first-snapshot.ts before after [rounds] [tiny,tabs,list,blank,click]
import { launch } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";
import { click, clickAndWaitForLoad } from "../tests/support/actions";
import assert from "node:assert/strict";

const [before, after, rounds = "16", modes = "tiny,quiet,tabs,list,blank"] = Bun.argv.slice(2);
if (!before || !after) throw Error("Supply two kasumi binaries");
const pages = await serveFixture("css-large-sheet");
const tiny = await serveFixture("http-basics");
const expected = new Map<string, string>();
const now = () => performance.now();

async function run(binary: string, mode: string) {
  const start = now();
  const app = await launch({}, binary);
  const { bidi } = app;
  const rss = async () => Number((await Bun.file(`/proc/${app.pid}/status`).text()).match(/VmRSS:\s+(\d+)/)![1]);
  const result: Record<string, number> = {};
  try {
    await bidi.send("session.new", { capabilities: {} });
    const create = async (i: number) => {
      const t = now();
      const { context } = await bidi.send("browsingContext.create", { type: "tab" });
      result["tab" + i] = now() - t;
      return context;
    };
    const context = await create(1);
    if (mode === "tabs") {
      result.rss1 = await rss();
      for (let i = 2; i <= 5; i++) await create(i);
      result.rss5 = await rss();
      return result;
    }
    if (mode !== "quiet") await bidi.send("session.subscribe", { events: ["browsingContext.load"] });
    const small = mode === "quiet" || mode === "tiny";
    const url = small ? tiny.origin + "/length" : pages.origin + "/forecast/list" + (mode === "blank" ? "?blank" : mode === "click" ? "?click" : "");
    let bytes = 0;
    const times: number[] = [];
    bidi.onReceive = data => { times.push(now()); bytes += Buffer.byteLength(data); };
    const t = now();
    await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
    bidi.onReceive = undefined;
    result.navigate = times.at(-1)! - t;
    if (small) {
      assert.equal(times.length, mode === "tiny" ? 2 : 1);
      if (mode === "tiny") result.gap = times[1]! - times[0]!;
      result.bytes = bytes;
      return result;
    }
    const take = async (key: string) => {
      const t0 = now();
      const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
      result[key] = now() - t0;
      const id = mode + key;
      if (!expected.has(id)) expected.set(id, snapshot);
      assert.equal(snapshot, expected.get(id));
      return snapshot as string;
    };
    assert.match(await take("list"), /City 0/);
    result.first = now() - start;
    const { nodes } = await bidi.send("browsingContext.locateNodes", {
      context, locator: { type: "css", value: 'a[href^="/forecast/table"]' }, maxNodeCount: 1,
    });
    if (mode === "click") {
      const startClick = now();
      const responses: number[] = [];
      let load = 0;
      let destination: string | undefined;
      bidi.onReceive = data => {
        const at = now();
        const msg = JSON.parse(data);
        if (msg.type === "success") responses.push(at);
        if (msg.method === "browsingContext.load" && msg.params.context === context) {
          destination = msg.params.url;
          load = at;
        }
      };
      if (binary === before && process.env.POLL_BASELINE === "1") {
        // Reproduce the former helper only for the single-tab comparison.
        await click(bidi, context, nodes[0]);
        while (!load && now() - startClick < 5000) await Bun.sleep(10);
      } else {
        await clickAndWaitForLoad(bidi, context, nodes[0]);
      }
      const end = now();
      bidi.onReceive = undefined;
      assert.equal(responses.length, 2);
      assert.ok(load);
      assert.equal(destination, pages.origin + "/forecast/table?click");
      result.perform = responses[0]! - startClick;
      result.release = responses[1]! - startClick;
      result.load = load - startClick;
      result.extra = end - Math.max(load, responses[1]!);
      result.click = end - startClick;
      result.startToClick = end - start;
    } else {
      await clickAndWaitForLoad(bidi, context, nodes[0]);
    }
    const table = await take("table");
    for (const text of ["Weekly forecast", "Day 149 forecast", "Sunny"]) assert.ok(table.includes(text), text);
    result.total = now() - t;
    result.rss = await rss();
    return result;
  } finally {
    await app.close();
  }
}

try {
  for (let i = 0; i < Number(rounds); i++) {
    for (const mode of modes.split(",")) {
      for (const binary of i % 2 ? [after, before] : [before, after]) {
        console.log(JSON.stringify({ binary, mode, ...await run(binary, mode) }));
      }
    }
  }
} finally {
  await pages.stop();
  await tiny.stop();
}
