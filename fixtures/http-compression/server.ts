// The same kind of document, compressed in the ways a server may choose after
// the browser has announced "Accept-Encoding: gzip, deflate".

import { constants, deflateRawSync, deflateSync, gzipSync } from "node:zlib";

/** Every request received, oldest first, so that tests can assert on what the browser sent. */
export const requests: { target: string; headers: Record<string, string> }[] = [];

const page = (title: string, text: string, extra = "") =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${title}</title></head>` +
  `<body><h1>${title}</h1><p>${text}</p>${extra}</body></html>`;

/** Text with little repetition, long enough to need several Huffman blocks and distant matches. */
export const largeText = (() => {
  let seed = 12345;
  const next = (bound: number) => {
    seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
    return (seed >>> 8) % bound;
  };
  const words: string[] = [];
  for (let i = 0; i < 60000; i++) {
    let word = "";
    for (let length = 2 + next(8); length > 0; length--) word += String.fromCharCode(97 + next(26));
    // Now and then repeat a word from far back, for matches near the 32K window limit.
    words.push(i % 7 === 0 && i > 6000 ? words[i - 5000 - next(1000)]! : word);
  }
  return words.join(" ");
})();

const html = { "Content-Type": "text/html; charset=utf-8" };
const encoded = (
  body: Uint8Array | ReadableStream,
  coding: string,
  headers: Record<string, string> = html,
) => new Response(body as BodyInit, { headers: { ...headers, "Content-Encoding": coding } });

/** Sends the body as many HTTP chunks of uneven sizes, so that codes are split anywhere. */
function inPieces(body: Uint8Array, coding: string): Response {
  const stream = new ReadableStream({
    async start(controller) {
      for (let offset = 0, size = 1; offset < body.length; offset += size, size = (size % 7) + 1) {
        controller.enqueue(body.slice(offset, offset + size));
        await Bun.sleep(0);
      }
      controller.close();
    },
  });
  return encoded(stream, coding);
}

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  requests.push({
    target: url.pathname + url.search,
    headers: Object.fromEntries(request.headers),
  });

  switch (url.pathname) {
    // Pages with goldens.
    case "/double-gzip":
      return encoded(gzipSync(gzipSync(page("Two layers", "Gzip twice."))), "gzip, gzip");
    case "/mixed-chunked":
      return inPieces(deflateSync(gzipSync(page("Mixed", "Gzip then deflate."))), "gzip, deflate");
    case "/gzip":
      return encoded(gzipSync(page("gzip", "The body is a gzip stream.")), "gzip");
    case "/deflate-zlib":
      return encoded(
        deflateSync(page("deflate with a zlib header", "The body is a zlib stream.")),
        "deflate",
      );
    case "/deflate-raw":
      return encoded(
        deflateRawSync(page("deflate without a header", "The body is a bare deflate stream.")),
        "deflate",
      );
    case "/gzip-chunked":
      return inPieces(
        gzipSync(page("gzip in chunks", "The gzip stream arrives a few bytes at a time.")),
        "gzip",
      );

    // The remaining routes are used by tests/bidi/compression.test.ts only.
    case "/stored":
      return encoded(gzipSync(page("stored", "Blocks without compression."), { level: 0 }), "gzip");
    case "/fixed":
      return encoded(
        gzipSync(page("fixed", "Blocks with the fixed Huffman codes."), {
          strategy: constants.Z_FIXED,
        }),
        "gzip",
      );
    case "/x-gzip":
      return encoded(gzipSync(page("x-gzip", "An old name for gzip.")), "x-gzip");
    case "/large":
      return encoded(gzipSync(page("large", largeText)), "gzip");
    case "/large-chunked":
      return inPieces(deflateSync(page("large", largeText.slice(0, 40000))), "deflate");
    case "/with-script":
      return encoded(
        gzipSync(
          page(
            "before the script",
            "A script changes the title.",
            '<script src="/title.js"></script>',
          ),
        ),
        "gzip",
      );
    case "/title.js":
      return encoded(gzipSync('document.title = "set by a compressed script";'), "gzip", {
        "Content-Type": "text/javascript",
      });
    case "/truncated": {
      const body = gzipSync(page("truncated", largeText.slice(0, 5000)));
      return encoded(body.subarray(0, body.length - 200), "gzip");
    }
    case "/corrupt": {
      const body = gzipSync(page("corrupt", largeText.slice(0, 5000)));
      body.fill(0xff, 100, 140);
      return encoded(body, "gzip");
    }
    case "/not-gzip":
      return encoded(
        new TextEncoder().encode(page("not gzip", "Plain text labelled gzip.")),
        "gzip",
      );
    case "/bad-checksum": {
      const body = gzipSync(page("bad checksum", "The CRC in the gzip trailer is wrong."));
      body[body.length - 8]! ^= 0xff;
      return encoded(body, "gzip");
    }
    case "/unknown-coding":
      return encoded(new TextEncoder().encode(page("unknown", "An unknown coding.")), "x-unknown");
  }
  return undefined;
};
