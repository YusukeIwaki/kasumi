// Generates the images used by fixtures. Deterministic; rerun after editing.
//
//   bun tools/make-fixture-images.ts

import { join } from "node:path";
import { PNG } from "pngjs";
import { FIXTURES } from "../tests/support/server";

type Color = [number, number, number];
type Paint = (x: number, y: number) => Color;

async function write(path: string, width: number, height: number, paint: Paint) {
  const png = new PNG({ width, height });
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const [r, g, b] = paint(x, y);
      png.data.set([r, g, b, 255], (y * width + x) * 4);
    }
  }
  await Bun.write(join(FIXTURES, path), PNG.sync.write(png));
}

const inEllipse = (x: number, y: number, cx: number, cy: number, rx: number, ry: number) =>
  ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2;

// portal-news: a thumbnail and an article photo (sky over a roof).
const photo: Paint = (x, y) =>
  y > 170 - x * 0.1 ? [176, 94, 62] : [150 + y / 4, 190 + y / 8, 235];
await write("portal-news/site/thumb.png", 80, 80, (x, y) => photo(x * 6, y * 3.4));
await write("portal-news/site/photo.png", 480, 270, photo);

// A small red square for fixtures that only need "an image".
for (const fixture of ["a11y-semantics", "a11y-aria"]) {
  await write(`${fixture}/site/pixel.png`, 40, 40, () => [220, 50, 40]);
}

// weather-radar: weather icons.
const cloud = (x: number, y: number) =>
  inEllipse(x, y, 18, 26, 12, 9) < 1 || inEllipse(x, y, 30, 22, 13, 11) < 1;
await write("weather-radar/site/icon-cloud.png", 48, 48, (x, y) =>
  cloud(x, y) ? [150, 155, 165] : [255, 255, 255],
);
await write("weather-radar/site/icon-rain.png", 48, 48, (x, y) => {
  if (cloud(x, y)) return [150, 155, 165];
  return y > 36 && y < 46 && x % 8 < 2 && x > 10 && x < 40 ? [50, 110, 230] : [255, 255, 255];
});

// weather-radar: a bay with land to the south and east, and a rain band that
// crosses from the west. Intensity grows towards the centre of the band.
const land = (x: number, y: number) =>
  y > 300 + 40 * Math.sin(x / 90) || inEllipse(x, y, 620, 200, 150, 260) < 1;
for (let frame = 0; frame < 7; frame++) {
  const centreX = 60 + frame * 85;
  await write(`weather-radar/site/frames/${frame}.png`, 640, 480, (x, y) => {
    const distance = inEllipse(x, y, centreX, 250 - frame * 8, 120, 190);
    if (distance < 0.08) return [224, 58, 47];
    if (distance < 0.3) return [242, 212, 61];
    if (distance < 1) return [127, 178, 240];
    return land(x, y) ? [226, 220, 196] : [207, 227, 245];
  });
}
