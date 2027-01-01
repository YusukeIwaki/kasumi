// External scripts that run when they arrive: the ones a script inserts, and
// the `async` ones of the parser. What is expected is what Chromium does
// with the same pages (HTML §4.12.1.1).

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

let server: FixtureServer;
beforeAll(async () => {
  server = await serveFixture("script-dynamic");
});
afterAll(() => server.stop());

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (path: string, wait = "complete") =>
  kasumi.bidi.send("browsingContext.navigate", { context, url: server.origin + path, wait });

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
  });
  if (result.type === "exception") throw new Error(result.exceptionDetails.text);
  return result.result.value;
}

test("inserted scripts run in the order they arrive, with a load event each", async () => {
  await navigate("/insert.html");
  // The insertion does not wait: the script goes on first.
  expect(await evaluate("order.join()")).toBe("after the insertions,fast:true,slow:true");
  expect(await evaluate("events.join()")).toBe("load /chunk.js,error /broken.js,load /chunk.js,window load:3");
});

test("the load event of the window waits for inserted scripts", async () => {
  await navigate("/insert.html", "interactive");
  expect(await evaluate("events.some((event) => event.startsWith('window load'))")).toBe(false);
  await Bun.sleep(400);
  expect(await evaluate("events.at(-1)")).toBe("window load:3");
});

test("async scripts run when they arrive; DOMContentLoaded does not wait for them", async () => {
  await navigate("/async.html");
  expect(await evaluate("order.join()")).toBe("inline,fast:true,deferred:true,slow:true");
  expect(await evaluate("events[0].startsWith('DOMContentLoaded:inline,')")).toBe(true);
  expect(await evaluate("events[0].includes('slow')")).toBe(false);
  expect(await evaluate("events.at(-1)")).toBe("load:inline,fast:true,deferred:true,slow:true");
});

test("a script inserted after the page has loaded runs too", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    script.src = "/chunk.js?name=late&delay=20";
    script.onload = () => resolve([window.order.join(), document.currentScript === null].join(" "));
    script.onerror = () => resolve("error");
    document.body.appendChild(script);
  })`);
  expect(outcome).toBe("late:true true");
});

test("the address can be given after the script is in the document, and only runs once", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    document.body.appendChild(script);
    script.onload = () => setTimeout(() => resolve(window.order.join()), 100);
    script.src = "/chunk.js?name=once";
    script.src = "/chunk.js?name=twice";
    document.body.appendChild(script);
  })`);
  expect(outcome).toBe("once:false");
});

test("a script that cannot be fetched gets an error event and does not run", async () => {
  await navigate("/");
  const outcome = await evaluate(`new Promise((resolve) => {
    const script = document.createElement("script");
    script.src = "/broken.js";
    script.onload = () => resolve("load");
    script.onerror = (event) => resolve([event.type, event.target === script, window.order === undefined].join());
    document.head.appendChild(script);
  })`);
  expect(outcome).toBe("error,true,true");
});

test("scripts that are not classic scripts, or are not in the document, are not fetched", async () => {
  await navigate("/");
  await evaluate(`(() => {
    const data = document.createElement("script");
    data.type = "application/json";
    data.src = "/chunk.js?name=data";
    document.body.appendChild(data);
    const detached = document.createElement("script");
    detached.src = "/chunk.js?name=detached";
    document.createElement("div").appendChild(detached);
  })()`);
  await Bun.sleep(150);
  expect(await evaluate("String(window.order)")).toBe("undefined");
});

test("inserted style sheets apply when they arrive, with a load or error event each", async () => {
  await navigate("/styles.html");
  await evaluate("again");
  expect((await evaluate("events.join('|')")).split("|")).toEqual([
    "after the insertions []",
    "load fast [fast]",
    "error /broken.css",
    "load slow [slow,fast]",
    // The load event of the window waited for all three.
    "window load:4",
    "inserted again",
    "load fast again [slow,fast]",
  ]);
});

test("parser links fire before window load and a preload can become a stylesheet", async () => {
  await navigate("/links.html");
  expect(await evaluate("events.join()")).toBe("parser,error,window");
  await navigate("/preload.html");
  expect(await evaluate("done")).toBe("preload,stylesheet");
});

test("links in subtrees, fragments and innerHTML, and changes to href and rel", async () => {
  await navigate("/");
  const result = await evaluate(`(async () => {
    const seen = [];
    const watch = (node, action) => new Promise(resolve => {
      node.onload = node.onerror = event => { seen.push(event.type); resolve(); };
      action();
    });
    const holder = document.createElement("div");
    holder.innerHTML = '<link rel="stylesheet" href="/sheet.css?name=a">';
    const link = holder.firstChild;
    await watch(link, () => document.body.append(holder));
    await watch(link, () => link.href = "/broken.css");
    const fragment = document.createDocumentFragment();
    const next = document.createElement("link");
    next.rel = "stylesheet";
    next.href = "/sheet.css?name=b";
    fragment.append(next);
    await watch(next, () => document.head.append(fragment));
    await new Promise(resolve => {
      window.mark = () => { seen.push("html"); resolve(); };
      holder.innerHTML = '<link href="/sheet.css?name=c" onload="mark()">';
      holder.firstChild.rel = "stylesheet";
    });
    await new Promise(resolve => {
      window.mark = () => { seen.push("direct"); resolve(); };
      holder.innerHTML = '<link rel="stylesheet" href="/sheet.css?name=a" onload="mark()">';
    });
    return seen.join();
  })()`);
  expect(result).toBe("load,error,load,html,direct");
});

test("cross-origin sheets are listed but their rules cannot be read or edited", async () => {
  const other = await serveFixture("script-dynamic");
  try {
    await navigate("/");
    const result = await evaluate(`(async () => {
      const link = document.createElement("link");
      link.rel = "stylesheet";
      link.href = "${other.origin}/sheet.css?name=other";
      await new Promise((resolve, reject) => {
        link.onload = resolve;
        link.onerror = reject;
        document.head.append(link);
      });
      const sheet = link.sheet;
      const results = [Array.from(document.styleSheets).includes(sheet)];
      for (const attempt of [() => sheet.cssRules, () => sheet.insertRule("p {}"), () => sheet.deleteRule(0)]) {
        try { attempt(); } catch (e) { results.push(e.name); }
      }
      return results.join();
    })()`);
    expect(result).toBe("true,SecurityError,SecurityError,SecurityError");
  } finally {
    await other.stop();
  }
});

test("editing a same-origin link sheet updates the cascade and its live rule list", async () => {
  await navigate("/links.html");
  const result = await evaluate(`(() => {
    const link = document.querySelector("link");
    const sheet = link.sheet;
    const rules = sheet.cssRules;
    const root = document.documentElement;
    const display = () => getComputedStyle(root).display;
    const values = [document.styleSheets[0] === sheet, rules.length, display()];
    sheet.insertRule("html { display: none; }", rules.length);
    values.push(rules.length, display());
    sheet.deleteRule(rules.length - 1);
    values.push(rules.length, display());
    return values.join();
  })()`);
  expect(result).toBe("true,2,block,3,none,2,block");
});
