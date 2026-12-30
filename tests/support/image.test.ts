import { expect, test } from "bun:test";
import { PNG } from "pngjs";
import { DEFAULT_THRESHOLD, compareImages } from "./image";

/** A white image with black rectangles [x, y, width, height]. */
function image(width: number, height: number, rects: number[][] = []): Uint8Array {
  const png = new PNG({ width, height });
  png.data.fill(255);
  for (const [x, y, w, h] of rects) {
    for (let yy = y!; yy < y! + h!; yy++) {
      for (let xx = x!; xx < x! + w!; xx++)
        png.data.fill(0, (yy * width + xx) * 4, (yy * width + xx) * 4 + 3);
    }
  }
  return PNG.sync.write(png);
}

test("identical images score 0", () => {
  const a = image(320, 256, [[10, 10, 100, 20]]);
  expect(compareImages(a, a).score).toBe(0);
});

test("a block shifted by a few pixels stays under the default threshold", () => {
  const golden = image(320, 256, [[10, 10, 100, 20]]);
  const actual = image(320, 256, [[12, 11, 100, 20]]);
  expect(compareImages(actual, golden).score).toBeLessThan(DEFAULT_THRESHOLD);
});

test("a missing large block exceeds the default threshold", () => {
  const golden = image(320, 256, [[0, 0, 320, 64]]);
  expect(compareImages(image(320, 256), golden).score).toBeGreaterThan(DEFAULT_THRESHOLD);
});

test("a full-size screenshot is scaled down to the golden", () => {
  const golden = image(320, 256, [[10, 10, 100, 20]]);
  const actual = image(1280, 1024, [[40, 40, 400, 80]]);
  expect(compareImages(actual, golden).score).toBeCloseTo(0, 5);
});

test("an incompatible size is an error", () => {
  expect(compareImages(image(300, 200), image(320, 256)).error).toBeString();
});
