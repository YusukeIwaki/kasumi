// Records what Chromium does in the cases of tests/bidi/cookie.cases.ts,
// over BiDi, into tests/bidi/cookie.chromium.json.
//
//   bun tools/cookie-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type CookieExpectations, CookieProbe, RULES } from "../tests/support/cookie_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  acceptInsecureCerts: true,
  // The names of the cases all lead to this machine, and not by way of a
  // proxy that the environment may name.
  args: ["--no-sandbox", "--no-proxy-server", `--host-resolver-rules=${RULES.chromium}`],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the tests send.
  const connection = (browser as any).connection;
  const probe = await CookieProbe.start(async (method, params) => (await connection.send(method, params)).result);
  const expectations: CookieExpectations = {
    chromium: await browser.version(),
    cases: await probe.run(),
  };
  await probe.stop();
  await Bun.write(
    new URL("../tests/bidi/cookie.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured ${expectations.cases.length} cases from ${expectations.chromium}`);
} finally {
  await browser.close();
}
