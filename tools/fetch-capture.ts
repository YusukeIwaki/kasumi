// Records what Chromium does with the scripts in tests/bidi/fetch.cases.ts,
// over BiDi, into tests/bidi/fetch.chromium.json.
//
//   bun tools/fetch-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type FetchExpectations, FetchProbe } from "../tests/support/fetch_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  args: ["--no-sandbox"],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the tests send.
  const connection = (browser as any).connection;
  const probe = new FetchProbe(async (method, params) => (await connection.send(method, params)).result);
  const expectations: FetchExpectations = {
    chromium: await browser.version(),
    cases: await probe.run(),
  };
  probe.stop();
  await Bun.write(
    new URL("../tests/bidi/fetch.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured ${expectations.cases.length} cases from ${expectations.chromium}`);
} finally {
  await browser.close();
}
