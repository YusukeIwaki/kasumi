import { expect, test } from "bun:test";
import { clickAndWaitForLoad, locateByRole } from "../support/actions";
import { launchWithSession } from "../support/kasumi";
import { serveFixture } from "../support/server";
import { launchTraced, traceTest } from "../support/trace";

traceTest("snapshot and pointer actions reuse the external sheet of each document", async () => {
  const server = await serveFixture("css-large-sheet");
  const app = await launchTraced();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("session.subscribe", { events: ["browsingContext.load"] });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/first", wait: "complete" });
    for (const [i, title] of ["first", "second"].entries()) {
      const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
      expect(snapshot).toContain(title);
      const { root } = await bidi.send("kasumi:accessibility.getTree", { context });
      expect(JSON.stringify(root)).toContain(title);
      expect(await (await fetch(server.origin + "/requests")).text()).toBe(String(i + 1));
      await app.waitForStderr(new RegExp("style parse .*/" + title + "$"));
      expect(app.stderrLines().filter(line => line.startsWith("style parse "))).toHaveLength(i + 1);
      if (!i) {
        const [link] = await locateByRole(bidi, context, "link", { name: "Continue" });
        await clickAndWaitForLoad(bidi, context, link!);
      }
    }
  } finally {
    await app.close();
    await server.stop();
  }
});

test("late link, layer order and edits to inline and adopted sheets invalidate styles", async () => {
  const server = await serveFixture("css-large-sheet");
  const app = await launchWithSession();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/first", wait: "complete" });
    const result = await bidi.send("script.evaluate", { target: { context }, awaitPromise: true,
      expression: `(async () => {
        const p = document.createElement('p');
        document.body.appendChild(p);
        const values = [];
        const read = () => values.push(getComputedStyle(p).display);
        const link = document.querySelector('link');
        const loaded = new Promise(resolve => link.onload = () => resolve());
        link.href = '/late.css';
        read();
        await loaded;
        read();
        const s = document.createElement('style');
        s.textContent = 'p { display: block }';
        document.head.appendChild(s);
        read();
        s.textContent = 'p { display: none }';
        read();
        const sheet = new CSSStyleSheet();
        sheet.replaceSync('p { display:block }');
        document.adoptedStyleSheets = [sheet];
        read();
        sheet.replaceSync('p { display:none }');
        read();
        return values.join(',');
      })()` });
    expect(result.result?.value).toBe("block,none,block,none,block,none");
  } finally {
    await app.close();
    await server.stop();
  }
});

test("imported rules precede local rules and declared layers keep their order", async () => {
  const server = await serveFixture("css-large-sheet");
  const app = await launchWithSession();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/cascade", wait: "complete" });
    for (const text of ["Local", "Changed"]) {
      const { snapshot } = await bidi.send("kasumi:agent.snapshot", { context });
      expect(snapshot).toContain(text);
      expect(snapshot).not.toContain("Imported");
      expect(snapshot).not.toContain("Layer");
      if (text === "Local") {
        await bidi.send("script.evaluate", {
          target: { context }, expression: "document.querySelector('.local').textContent = 'Changed'",
          awaitPromise: false,
        });
      }
    }
  } finally {
    await app.close();
    await server.stop();
  }
});
