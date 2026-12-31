// Records what Chromium does with the forms of fixtures/nav-form, over BiDi,
// into tests/bidi/form.chromium.json.
//
//   bun tools/form-capture.ts
//
// Chromium is found via KASUMI_CHROME, else /usr/bin/google-chrome.

import puppeteer from "puppeteer-core";
import { type FormExpectations, FormProbe } from "../tests/support/form_probe";

const browser = await puppeteer.launch({
  executablePath: process.env.KASUMI_CHROME ?? "/usr/bin/google-chrome",
  headless: true,
  protocol: "webDriverBiDi",
  args: ["--no-sandbox"],
});
try {
  // Puppeteer's own BiDi connection: the commands are the ones the tests send.
  const connection = (browser as any).connection;
  const probe = await FormProbe.start(async (method, params) => (await connection.send(method, params)).result);
  const expectations: FormExpectations = {
    chromium: await browser.version(),
    cases: await probe.run(),
  };
  await probe.stop();
  await Bun.write(
    new URL("../tests/bidi/form.chromium.json", import.meta.url),
    `${JSON.stringify(expectations, null, 2)}\n`,
  );
  console.log(`captured ${expectations.cases.length} cases from ${expectations.chromium}`);
} finally {
  await browser.close();
}
