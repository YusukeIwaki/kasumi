// Each route frames the same kind of document differently on the wire.

/** Every request received, oldest first, so that tests can assert on what the browser sent. */
export const requests: { target: string; headers: Record<string, string> }[] = [];

const page = (title: string, text: string) =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${title}</title></head>` +
  `<body><h1>${title}</h1><p>${text}</p></body></html>`;

const html = { "Content-Type": "text/html; charset=utf-8" };

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  requests.push({
    target: url.pathname + url.search,
    headers: Object.fromEntries(request.headers),
  });

  switch (url.pathname) {
    case "/length":
      // A string body is sent with Content-Length.
      return new Response(page("Content-Length", "The body length is announced up front."), {
        headers: html,
      });
    case "/chunked": {
      // A stream body is sent with Transfer-Encoding: chunked, here split mid-tag.
      const body = page("Chunked", "The body arrives in several chunks.");
      const parts = [body.slice(0, 20), body.slice(20, 95), body.slice(95)];
      const stream = new ReadableStream({
        async start(controller) {
          for (const part of parts) {
            controller.enqueue(new TextEncoder().encode(part));
            await Bun.sleep(5);
          }
          controller.close();
        },
      });
      return new Response(stream, { headers: html });
    }
    case "/close":
      return new Response(page("Connection close", "The body ends when the connection closes."), {
        headers: { ...html, Connection: "close" },
      });
    case "/missing":
      return new Response(page("Not Found", "A 404 response still has a document."), {
        status: 404,
        headers: html,
      });
  }
  return undefined;
};
