// Records what Chromium does with the URLs in tests/bidi/url.cases.ts, over
// BiDi, into tests/bidi/url.chromium.json.
//
//   bun tools/url-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type UrlExpectations, UrlProbe } from "../tests/support/url_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  args: ["--no-sandbox"],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the tests send.
  const connection = (browser as any).connection;
  const send = async (method: string, params: Record<string, unknown>) => {
    try {
      return (await connection.send(method, params)).result;
    } catch (error: any) {
      // "Protocol error (browsingContext.navigate): invalid argument Invalid URL: x"
      const code = /\): ([a-z ]+?) [A-Z]/.exec(String(error.message))?.[1];
      throw Object.assign(new Error(error.message), { code: code ?? "unknown error" });
    }
  };
  const probe = new UrlProbe(send);
  const expectations: UrlExpectations = {
    chromium: await browser.version(),
    ...(await probe.run()),
  };
  probe.stop();
  await Bun.write(
    new URL("../tests/bidi/url.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured from ${expectations.chromium}`);
} finally {
  await browser.close();
}
