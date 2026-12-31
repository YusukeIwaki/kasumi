// Receives forms. Every request is recorded, and /echo answers with a page
// that shows what it received, the way the page after a form usually does.

export const received: {
  method: string;
  target: string;
  headers: Record<string, string>;
  body: string;
}[] = [];

const escape = (text: string) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;");

export default async (request: Request): Promise<Response | undefined> => {
  const url = new URL(request.url);
  if (!["/echo", "/see-other", "/keep-method"].includes(url.pathname)) return undefined;
  const body = await request.text();
  const headers: Record<string, string> = {};
  for (const name of ["content-type", "origin", "referer"]) {
    const value = request.headers.get(name);
    if (value !== null) headers[name] = value;
  }
  received.push({ method: request.method, target: url.pathname + url.search, headers, body });

  // Post/Redirect/Get, and a redirect that has the form sent again.
  if (url.pathname === "/see-other") {
    return new Response(null, { status: 303, headers: { Location: "/echo?after=see-other" } });
  }
  if (url.pathname === "/keep-method") {
    return new Response(null, { status: 307, headers: { Location: "/echo?after=keep-method" } });
  }
  return new Response(
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Received</title></head><body>` +
      `<h1>Received</h1><p>${request.method} ${escape(url.pathname + url.search)}</p>` +
      `<pre>${escape(body)}</pre></body></html>`,
    { headers: { "Content-Type": "text/html; charset=utf-8" } },
  );
};
