// Records what Chromium gives for the media element expressions in
// tests/bidi/media.cases.ts, over BiDi, into tests/bidi/media.chromium.json.
//
//   bun tools/media-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type MediaExpectations, runMediaCases } from "../tests/support/media_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  args: ["--no-sandbox"],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the test sends.
  const connection = (browser as any).connection;
  const send = async (method: string, params: Record<string, unknown>) => (await connection.send(method, params)).result;
  const expectations: MediaExpectations = {
    chromium: await browser.version(),
    cases: await runMediaCases(send),
  };
  await Bun.write(
    new URL("../tests/bidi/media.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured from ${expectations.chromium}`);
} finally {
  await browser.close();
}
