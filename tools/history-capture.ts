// Records what Chromium does in the cases of tests/bidi/history.cases.ts,
// over BiDi, into tests/bidi/history.chromium.json.
//
//   bun tools/history-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type HistoryExpectations, HistoryProbe } from "../tests/support/history_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  // kasumi fetches a document again when the history leads back to it, so
  // Chromium is kept from bringing documents back from its cache of them.
  args: ["--no-sandbox", "--disable-features=BackForwardCache"],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the tests send.
  const connection = (browser as any).connection;
  const probe = await HistoryProbe.start(
    async (method, params) => (await connection.send(method, params)).result,
    (listener) => {
      const emit = connection.emit.bind(connection);
      connection.emit = (method: string, params: unknown) => {
        if (typeof method === "string" && method.includes(".")) listener({ method, params });
        return emit(method, params);
      };
    },
  );
  const expectations: HistoryExpectations = {
    chromium: await browser.version(),
    cases: await probe.run(),
  };
  await probe.stop();
  await Bun.write(
    new URL("../tests/bidi/history.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured ${expectations.cases.length} cases from ${expectations.chromium}`);
} finally {
  await browser.close();
}
