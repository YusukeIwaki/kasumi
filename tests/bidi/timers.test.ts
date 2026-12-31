import { afterEach, beforeEach, expect, test } from "bun:test";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

async function evaluate(expression: string, target: string = context) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context: target },
    awaitPromise: false,
  });
  return result.type === "success" ? result.result.value : result.exceptionDetails.text;
}

test("setTimeout runs its callback after the delay, in real time", async () => {
  await evaluate("globalThis.log = []; setTimeout(() => log.push('fired'), 80); 0");
  expect(await evaluate("log.join()")).toBe("");
  await Bun.sleep(30);
  expect(await evaluate("log.join()")).toBe("");
  await Bun.sleep(120);
  expect(await evaluate("log.join()")).toBe("fired");
});

test("timers fire in order of their time, then of their creation", async () => {
  await evaluate(`globalThis.log = [];
    setTimeout(() => log.push("c"), 60);
    setTimeout(() => log.push("a"), 10);
    setTimeout(() => log.push("b"), 10);
    setTimeout((x, y) => log.push(x + y), 30, "args", "!"); 0`);
  await Bun.sleep(150);
  expect(await evaluate("log.join()")).toBe("a,b,args!,c");
});

test("clearTimeout cancels a timer, also from another timer's callback", async () => {
  await evaluate(`globalThis.log = [];
    const cancelled = setTimeout(() => log.push("cancelled"), 20);
    clearTimeout(cancelled);
    const later = setTimeout(() => log.push("later"), 40);
    setTimeout(() => { log.push("first"); clearTimeout(later); }, 20); 0`);
  await Bun.sleep(120);
  expect(await evaluate("log.join()")).toBe("first");
});

test("setInterval repeats until clearInterval", async () => {
  await evaluate(`globalThis.count = 0;
    const id = setInterval(() => { if (++count === 3) clearInterval(id); }, 20); 0`);
  await Bun.sleep(250);
  expect(await evaluate("count")).toBe(3);
});

test("a timer callback that throws does not stop later timers", async () => {
  await evaluate(`globalThis.log = [];
    setTimeout(() => { throw new Error("expected by the test") }, 10);
    setTimeout(() => log.push("still runs"), 20); 0`);
  await Bun.sleep(100);
  expect(await evaluate("log.join()")).toBe("still runs");
});

test("microtasks run before script.evaluate returns", async () => {
  await evaluate(
    "globalThis.log = []; queueMicrotask(() => log.push('micro')); Promise.resolve().then(() => log.push('then')); 0",
  );
  expect(await evaluate("log.join()")).toBe("micro,then");
});

test("timers of one context do not leak into another", async () => {
  const other = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  await evaluate("globalThis.fired = false; setTimeout(() => { fired = true }, 20); 0");
  await evaluate("globalThis.fired = false; 0", other.context);
  await Bun.sleep(100);
  expect(await evaluate("fired")).toBe(true);
  expect(await evaluate("fired", other.context)).toBe(false);
});

// A page that changes over time is not compared with a golden of its own:
// what it looks like depends on when one looks. Its final state is compared
// with the golden of a page that is in that state from the start.
test("a page that timers, microtasks and animation frames write to ends up like Chromium's", async () => {
  const server = await serveFixture("js-timers");
  try {
    await kasumi.bidi.send("browsingContext.navigate", {
      context,
      url: `${server.origin}/`,
      wait: "complete",
    });
    const finished = await kasumi.bidi.send("script.evaluate", {
      expression: "done",
      target: { context },
      awaitPromise: true,
    });
    expect(finished.result).toEqual({ type: "number", value: 8 });
    await expectA11yToMatchGolden(kasumi.bidi, context, "js-timers", "after");
  } finally {
    await server.stop();
  }
});

test("idle work runs asynchronously, can be cancelled, and reports an expired timeout", async () => {
  const finished = await kasumi.bidi.send("script.evaluate", {
    target: { context },
    awaitPromise: true,
    expression: `new Promise(resolve => {
      const log = [];
      const cancelled = requestIdleCallback(() => log.push("cancelled"));
      cancelIdleCallback(cancelled);
      requestIdleCallback(deadline => {
        const time = deadline.timeRemaining();
        log.push(deadline instanceof IdleDeadline, deadline.didTimeout, time >= 0 && time <= 50);
        requestIdleCallback(late => {
          log.push(late.didTimeout, late.timeRemaining());
          resolve(log.join(","));
        }, {timeout: 1});
        const until = Date.now() + 10;
        while (Date.now() < until) {}
      });
      queueMicrotask(() => log.push("microtask"));
      log.push("sync");
    })`,
  });
  expect(finished.result.value).toBe("sync,microtask,true,false,true,true,0");
});

test("an already due timer can cancel pending idle work", async () => {
  const finished = await kasumi.bidi.send("script.evaluate", {
    target: { context },
    awaitPromise: true,
    expression: `new Promise(resolve => {
      const log = [];
      const id = requestIdleCallback(() => log.push("cancelled"));
      setTimeout(() => {
        cancelIdleCallback(id);
        log.push("timer");
      }, 0);
      requestIdleCallback(() => resolve([...log, "idle"].join(",")));
    })`,
  });
  expect(finished.result.value).toBe("timer,idle");
});
