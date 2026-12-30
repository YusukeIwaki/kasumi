// Each route frames the same kind of document differently on the wire.
// Routes with an "ms" parameter answer after that many milliseconds.

/** Every request received, oldest first, so that tests can assert on what the browser sent. */
export const requests: {
  target: string;
  headers: Record<string, string>;
  /** The client's port: the same for requests sent over one connection. */
  port: number;
}[] = [];

/** Requests being answered now, and the most there were at once since `peak` was reset. */
export const load = { current: 0, peak: 0 };

async function delay(url: URL): Promise<void> {
  load.peak = Math.max(load.peak, ++load.current);
  await Bun.sleep(Number(url.searchParams.get("ms") ?? 0));
  load.current--;
}

const page = (title: string, text: string) =>
  `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${title}</title></head>` +
  `<body><h1>${title}</h1><p>${text}</p></body></html>`;

const html = { "Content-Type": "text/html; charset=utf-8" };

export default async (
  request: Request,
  server: Bun.Server<undefined>,
): Promise<Response | undefined> => {
  const url = new URL(request.url);
  requests.push({
    target: url.pathname + url.search,
    headers: Object.fromEntries(request.headers),
    port: server.requestIP(request)?.port ?? 0,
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
    case "/slow":
      await delay(url);
      return new Response(page("Slow", "The response takes a while."), { headers: html });
    case "/chain":
      // Once loaded, the page runs a chain of zero-delay timers and reports how long it took.
      await delay(url);
      return new Response(
        `<!doctype html><title>running</title><script>
          addEventListener("load", () => {
            const started = performance.now();
            let steps = 0;
            const step = () => {
              if (++steps < 200) setTimeout(step, 0);
              else document.title = "done " + Math.round(performance.now() - started);
            };
            step();
          });
        </script>`,
        { headers: html },
      );
    case "/slow.js":
      await delay(url);
      return new Response(`document.title += "${url.searchParams.get("mark") ?? ""}";`, {
        headers: { "Content-Type": "text/javascript" },
      });
    case "/slow.css":
      await delay(url);
      return new Response("h1 { display: none }", { headers: { "Content-Type": "text/css" } });
    case "/slow-style": {
      // The document is parsed long before its style sheet arrives.
      const link = `<link rel="stylesheet" href="/slow.css${url.search}">`;
      return new Response(page("Slow style", "The style sheet takes a while.") + link, {
        headers: html,
      });
    }
    case "/slow-scripts": {
      // More subresources than a browser opens connections to one host.
      const count = Number(url.searchParams.get("count"));
      const ms = url.searchParams.get("ms");
      const scripts = Array.from(
        { length: count },
        (_, i) => `<script defer src="/slow.js?ms=${ms}&mark=${i}"></script>`,
      );
      return new Response(page("", "Many scripts.") + scripts.join(""), { headers: html });
    }
    case "/blocking-script": {
      // The parser waits for the script before it reaches the paragraph.
      const script = `<script src="/slow.js${url.search}&mark=!"></script>`;
      return new Response(
        `<!doctype html><title>Blocked</title>${script}<p>After the script.</p>`,
        { headers: html },
      );
    }
  }
  return undefined;
};
