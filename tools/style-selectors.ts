// Run with a style-trace release binary. Each sample starts a new process.
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const server = await serveFixture("css-large-sheet");
try {
  for (const size of ["small", "large"]) {
    for (let i = 0; i < 5; i++) {
      const modes = ["on", "unfiltered"];
      for (const mode of i % 2 ? modes.reverse() : modes) {
        const app = await launchWithSession({}, { KASUMI_STYLE_TRACE: mode });
        const { bidi } = app;
        try {
          const { context } = await bidi.send("browsingContext.create", { type: "tab" });
          const url = server.origin + "/selectors?" + size;
          await bidi.send("browsingContext.navigate", { context, url, wait: "complete" });
          await bidi.send("kasumi:agent.snapshot", { context });
          const line = await app.waitForStderr(/^style compute /);
          const status = await Bun.file(`/proc/${app.pid}/status`).text();
          console.log(size, mode, line, "rss_kib=" + status.match(/VmRSS:\s+(\d+)/)![1]);
        } finally {
          await app.close();
        }
      }
    }
  }
} finally {
  await server.stop();
}
