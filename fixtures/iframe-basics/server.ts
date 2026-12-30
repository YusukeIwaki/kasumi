// The outer page embeds the inner one three ways: from the same origin, from
// another origin (the same server under another host name), and inline.

/** The path of every request received, oldest first. */
export const requests: string[] = [];

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  requests.push(url.pathname);
  if (url.pathname !== "/") return undefined;
  const elsewhere = `http://localhost:${url.port}/inner.html`;
  return new Response(
    `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Outer document</title>
    <style>
      iframe { width: 200px; height: 80px; }
    </style>
  </head>
  <body>
    <h1>Frames</h1>
    <p><iframe title="Same origin" src="/inner.html"></iframe></p>
    <p><iframe title="Another origin" src="${elsewhere}"></iframe></p>
    <p><iframe title="Inline" srcdoc="<p>Written inline</p>"></iframe></p>
    <p><iframe src="/inner.html"></iframe></p>
    <p>After the frames</p>
  </body>
</html>`,
    { headers: { "Content-Type": "text/html; charset=utf-8" } },
  );
};
