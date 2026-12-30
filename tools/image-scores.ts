// Prints how far each fixture page's screenshot is from its golden.
//
//   bun tools/image-scores.ts [fixture...]
//
// A development aid for layout and paint work; the golden tests are the judge.

import { goldenPath, listFixtures, loadFixture } from "../tests/support/fixture";
import { compareImages } from "../tests/support/image";
import { launchWithSession } from "../tests/support/kasumi";
import { serveFixture } from "../tests/support/server";

const names = process.argv.length > 2 ? process.argv.slice(2) : listFixtures();
const kasumi = await launchWithSession();
for (const name of names) {
  const fixture = await loadFixture(name);
  const server = await serveFixture(name);
  for (const page of fixture.pages) {
    const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
    await kasumi.bidi.send("browsingContext.navigate", {
      context,
      url: server.origin + page.path,
      wait: "complete",
    });
    const { data } = await kasumi.bidi.send("browsingContext.captureScreenshot", { context });
    const actual = Buffer.from(data, "base64");
    const diff = compareImages(actual, await Bun.file(goldenPath(name, page.name, "png")).bytes());
    await Bun.write(goldenPath(name, page.name, "png").replace(".png", ".actual.png"), actual);
    console.log(
      `${diff.score.toFixed(3)} ${page.image.padEnd(7)} ${name}/${page.name}${diff.error ? ` (${diff.error})` : ""}`,
    );
    await kasumi.bidi.send("browsingContext.close", { context });
  }
  await server.stop();
}
await kasumi.close();
