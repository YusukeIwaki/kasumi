// Dynamic pages for BiDi measurements. The golden page still uses static files.
const requests = new WeakMap<Bun.Server<undefined>, number>();

export default async function handle(request: Request, server: Bun.Server<undefined>) {
  const { pathname, search } = new URL(request.url);
  if (pathname === "/requests") return new Response(String(requests.get(server) ?? 0));
  if (pathname === "/shared.css") {
    requests.set(server, (requests.get(server) ?? 0) + 1);
    if (search === "?blank") {
      const bytes = Bun.file(import.meta.dir + "/site/large.css").size;
      return new Response(" ".repeat(bytes), { headers: { "Content-Type": "text/css" } });
    }
    return new Response(Bun.file(import.meta.dir + "/site/large.css"));
  }
  if (pathname === "/first" || pathname === "/second") {
    return new Response(`<!doctype html><link rel="stylesheet" href="/shared.css${search}">
      <h1>${pathname.slice(1)}</h1><a href="/second">Continue</a>`, {
      headers: { "Content-Type": "text/html" },
    });
  }
  if (pathname === "/late.css") {
    await Bun.sleep(40);
    return new Response("@layer base, top; @layer top { p { display:none } } @layer base { p {display:block} }",
      { headers: { "Content-Type": "text/css" } });
  }
}
