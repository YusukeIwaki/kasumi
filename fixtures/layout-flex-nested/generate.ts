// Writes site/index.html: a hundred entries, each four rows of flex deep.
//
//   bun fixtures/layout-flex-nested/generate.ts

import { resolve } from "node:path";

const WORDS = [
  "harbor", "lantern", "meadow", "copper", "signal", "orchard", "granite", "ribbon",
  "compass", "willow", "ember", "paper", "tunnel", "saddle", "velvet", "marble",
];
const sentence = (seed: number, length: number) =>
  Array.from({ length }, (_, index) => WORDS[(seed * 7 + index * 5) % WORDS.length]).join(" ");

const entries: string[] = [];
for (let index = 0; index < 100; index++) {
  const classes = ["entry"];
  // Widths: every fourth entry is capped, every seventh is a share of the page.
  if (index % 4 === 1) classes.push("capped");
  if (index % 7 === 3) classes.push("share");
  // Alignment across: most entries stretch their items.
  if (index % 5 === 2) classes.push("middle");
  if (index % 6 === 4) classes.push("top-lead");
  // Positioned boxes and stacking.
  if (index % 3 === 0) classes.push("badged");
  if (index % 8 === 5) classes.push("raised");
  if (index % 9 === 7) classes.push("faded");
  const badge = index % 3 === 0 ? `<span class="badge"></span>` : "";
  const pin = index % 10 === 6 ? `<span class="pin"></span>` : "";
  const tagClass = index % 11 === 2 ? "tag fixed" : "tag";
  entries.push(`<div class="${classes.join(" ")}" id="entry-${index}">
  <div class="lead"><span class="icon"></span><a href="/item/${index}">Item ${index}</a>${badge}</div>
  <div class="body">
    <div class="meta">
      <a class="${tagClass}" href="/topic/${index % 13}">Topic ${index % 13}</a>
      <span class="icon small"></span>
      <div class="text">
        <span class="icon"></span>
        <p>${pin}${sentence(index, 6 + (index * 11) % 40)}</p>
      </div>
    </div>
  </div>
</div>`);
}

const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Nested flex rows</title>
<style>
body { margin: 0; padding: 16px; font: 14px/20px sans-serif; background: #f4f1ea; }
p { margin: 0; }
a { color: #1c4bb8; }
.note { float: right; width: 220px; height: 150px; margin: 0 0 8px 12px; background: #e0c060; }
.entry { display: flex; gap: 8px; margin-bottom: 6px; padding: 6px; background: #ffffff; border: 1px solid #999999; }
.lead { display: flex; gap: 4px; padding: 2px; background: #dde6f5; }
.body { display: flex; flex-grow: 1; gap: 8px; }
.meta { display: flex; flex-grow: 1; gap: 6px; }
.text { display: flex; flex-grow: 1; flex-shrink: 1; gap: 4px; background: #eeeeee; }
.icon { flex: none; width: 24px; height: 24px; background: #1c4bb8; }
.icon.small { width: 12px; height: 12px; background: #e03a2f; }
.tag { padding: 0 4px; background: #cfe8d4; }
.tag.fixed { width: 90px; }
.capped { max-width: 560px; }
.share { width: 70%; }
.middle { align-items: center; }
.top-lead .lead { align-self: flex-start; }
.badged .lead { position: relative; }
.badge { position: absolute; top: -3px; right: -3px; z-index: 2; width: 8px; height: 8px; background: #e03a2f; }
.raised .tag { position: relative; top: 2px; z-index: 1; }
.faded .text { position: relative; opacity: 0.8; }
.pin { float: right; width: 30px; height: 30px; margin-left: 6px; background: #2a9d4a; }
.entry:hover { background: #fff6cc; }
.entry:hover .tag { padding: 0 14px; }
</style>
</head>
<body>
<div class="note"></div>
${entries.join("\n")}
</body>
</html>
`;
await Bun.write(resolve(import.meta.dir, "site/index.html"), html);
