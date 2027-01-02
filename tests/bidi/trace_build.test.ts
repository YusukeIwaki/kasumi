// Whether the binary under test writes the style trace is said by the one who
// runs the tests (KASUMI_NO_TRACE, see tests/support/trace.ts). This checks it
// against the binary, in both directions and in every build: tests must not
// be skipped for a binary that could run them, and a released binary must not
// carry the diagnostics.

import { expect, test } from "bun:test";
import { serveFixture } from "../support/server";
import { launchTraced, TRACES } from "../support/trace";

test(`the binary ${TRACES ? "writes" : "does not write"} the style trace`, async () => {
  const server = await serveFixture("css-basics");
  const app = await launchTraced();
  const { bidi } = app;
  try {
    const { context } = await bidi.send("browsingContext.create", { type: "tab" });
    await bidi.send("browsingContext.navigate", { context, url: server.origin + "/", wait: "complete" });
    // Asking for a size computes the styles and lays the document out.
    const { result } = await bidi.send("script.evaluate", {
      target: { context }, awaitPromise: false,
      expression: `const width = document.body.offsetWidth; console.error("end of the probe"); width`,
    });
    expect(result.value).toBeGreaterThan(0);
    // Standard error is read in order: what was written for the styles and
    // the layout has arrived once this line has.
    await app.waitForStderr(/end of the probe$/);
    const traced = app.stderrLines().filter(line => /^(style|layout) /.test(line));
    if (TRACES) {
      // A release build fails here: run its tests with KASUMI_NO_TRACE=1.
      expect(traced).toContainEqual(expect.stringMatching(/^style compute /));
      expect(traced).toContainEqual(expect.stringMatching(/^style layout /));
    } else {
      expect(traced).toEqual([]);
    }
  } finally {
    await app.close();
    await server.stop();
  }
});
