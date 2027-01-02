// Four pointer moves in a fresh document: first, same, sibling, other subtree.
import { launchWithSession } from "../tests/support/kasumi";

for (const depth of [1, 16]) {
  for (const listen of [false, true]) {
    const app = await launchWithSession();
    const { bidi } = app;
    try {
      const { context } = await bidi.send("browsingContext.create", { type: "tab" });
      const nest = (body: string) => "<div>".repeat(depth) + body + "</div>".repeat(depth);
      const html = "<style>body{margin:0} p{height:30px;margin:0}</style>" +
        nest("<p id=a>A</p><p id=b>B</p>") + nest("<p id=c>C</p>");
      const expression = `document.body.innerHTML = ${JSON.stringify(html)};
        globalThis.moves = [];
        if (${listen}) for (const prefix of ["mouse","pointer"]) {
          for (const type of ["enter","over","move","out","leave"]) {
            document.addEventListener(prefix + type, e => moves.push(e.type + ":" + e.target.id), true);
          }
        }`;
      const evaluate = async (expression: string) => (await bidi.send("script.evaluate", {
        expression, target: { context }, awaitPromise: false,
      })).result.value;
      await evaluate(expression);
      await bidi.send("kasumi:agent.snapshot", { context });
      const times = [];
      for (const y of [10, 15, 40, 70]) {
        const start = performance.now();
        await bidi.send("input.performActions", {
          context, actions: [{ type: "pointer", id: "mouse", actions: [{ type: "pointerMove", x: 10, y }] }],
        });
        times.push(performance.now() - start);
      }
      console.log(JSON.stringify({ depth, listen, times, events: await evaluate("moves.join(' ')") }));
    } finally {
      await app.close();
    }
  }
}
