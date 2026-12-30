// The "roughly looks the same" image comparison. See docs/golden.md.
//
// Both images are reduced to blurred grayscale. The score is the total
// difference divided by the total "ink" of both images, where ink is how far a
// pixel is from the golden's background (its median gray). 0 means identical;
// 1 means nothing overlaps, e.g. a blank page against any content. Being
// relative to the amount of content, a mostly empty page is not an easy pass. The actual
// image may be an integer multiple of the golden's size (a full 1280x1024
// screenshot against a 320x256 golden); it is scaled down first.

import { PNG } from "pngjs";

export const GOLDEN_WIDTH = 320;
export const GOLDEN_HEIGHT = 256;
/** Used when fixture.json does not set imageThreshold. */
export const DEFAULT_THRESHOLD = 0.3;

/** In golden pixels. Large on purpose: only the rough placement of content matters. */
const BLUR_RADIUS = 4;

export interface ImageDiff {
  score: number;
  /** Set when the images cannot be compared at all. */
  error?: string;
}

export function compareImages(actualPng: Uint8Array, goldenPng: Uint8Array): ImageDiff {
  const actual = PNG.sync.read(Buffer.from(actualPng));
  const golden = PNG.sync.read(Buffer.from(goldenPng));
  const factor = actual.width / golden.width;
  if (!Number.isInteger(factor) || actual.height !== golden.height * factor) {
    return {
      score: 1,
      error: `size is ${actual.width}x${actual.height}, which is not a multiple of the golden's ${golden.width}x${golden.height}`,
    };
  }
  const a = blur(downscale(grayscale(actual), actual.width, factor), golden.width, golden.height);
  const b = blur(grayscale(golden), golden.width, golden.height);
  const background = Float32Array.from(b).sort()[b.length >> 1]!;
  let difference = 0;
  let ink = 0;
  for (let i = 0; i < a.length; i++) {
    difference += Math.abs(a[i]! - b[i]!);
    ink += Math.abs(a[i]! - background) + Math.abs(b[i]! - background);
  }
  return { score: ink < 1 ? 0 : difference / ink };
}

function grayscale(png: PNG): Float32Array {
  const gray = new Float32Array(png.width * png.height);
  for (let i = 0; i < gray.length; i++) {
    const alpha = png.data[i * 4 + 3]! / 255;
    const luma =
      0.299 * png.data[i * 4]! + 0.587 * png.data[i * 4 + 1]! + 0.114 * png.data[i * 4 + 2]!;
    gray[i] = luma * alpha + 255 * (1 - alpha); // composite on white
  }
  return gray;
}

/** Averages factor x factor blocks, e.g. a 1280x1024 screenshot down to 320x256. */
function downscale(source: Float32Array, width: number, factor: number): Float32Array {
  if (factor === 1) return source;
  const outWidth = width / factor;
  const output = new Float32Array(source.length / (factor * factor));
  for (let i = 0; i < source.length; i++) {
    const x = Math.floor((i % width) / factor);
    const y = Math.floor(Math.floor(i / width) / factor);
    output[y * outWidth + x]! += source[i]! / (factor * factor);
  }
  return output;
}

/** Two passes of a box blur, so that glyph shapes and small offsets do not matter. */
function blur(input: Float32Array, width: number, height: number): Float32Array {
  let source = input;
  for (let pass = 0; pass < 2; pass++) {
    const output = new Float32Array(source.length);
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        let sum = 0;
        let count = 0;
        for (let dy = -BLUR_RADIUS; dy <= BLUR_RADIUS; dy++) {
          for (let dx = -BLUR_RADIUS; dx <= BLUR_RADIUS; dx++) {
            const xx = x + dx;
            const yy = y + dy;
            if (xx < 0 || yy < 0 || xx >= width || yy >= height) continue;
            sum += source[yy * width + xx]!;
            count++;
          }
        }
        output[y * width + x] = sum / count;
      }
    }
    source = output;
  }
  return source;
}
