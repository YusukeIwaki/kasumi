// Writes site/index.html and site/large.css: a style sheet of the size a
// utility-class framework produces, and a page that uses a part of it.
//
//   bun fixtures/css-large-sheet/generate.ts

const RULES = 4000;
const ROWS = 300;

const css: string[] = [];
for (let i = 0; i < RULES; i++) {
  // Most rules match nothing on the page, as in a real framework build.
  css.push(`.u-${i} { margin-top: ${i % 7}px }`);
  if (i % 4 === 0) css.push(`.card-${i} > .title, .card-${i} .body p { font-weight: bold }`);
  if (i % 10 === 0) css.push(`section[data-kind="k${i}"] li:nth-child(odd) { color: #333 }`);
  if (i % 25 === 0) css.push(`#row-${i} .gone-${i % 3} { display: none }`);
}
css.push(`.hide { display: none }`, `.row:has(.flag) .when-flagged { display: none }`);
css.push(`ul.square > li { list-style-type: square }`, `.row .upper { text-transform: uppercase }`);

const rows: string[] = [];
for (let i = 0; i < ROWS; i++) {
  const flag = i % 5 === 0 ? `<i class="flag u-${i}">flag</i> ` : "";
  rows.push(
    `<section id="row-${i}" class="row card-${i} u-${i} u-${i + 1}" data-kind="k${i}">` +
      `<h2 class="title u-${i + 2}">Row ${i}</h2>` +
      `<div class="body u-${i + 3}"><p class="u-${i + 4}">${flag}Text of row ${i} <span class="upper">shout</span>` +
      ` <span class="gone-${i % 3}">gone-${i % 3}</span> <span class="when-flagged">unflagged</span>` +
      `${i % 7 === 0 ? ' <span class="hide">hidden</span>' : ""}</p>` +
      `<ul class="${i % 2 ? "square" : ""} u-${i + 5}"><li class="u-${i + 6}">one</li><li>two</li></ul></div></section>`,
  );
}
const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Large style sheet</title>
<link rel="stylesheet" href="large.css">
</head>
<body>
<h1>Large style sheet</h1>
${rows.join("\n")}
</body>
</html>
`;
await Bun.write(`${import.meta.dir}/site/large.css`, css.join("\n") + "\n");
await Bun.write(`${import.meta.dir}/site/index.html`, html);
