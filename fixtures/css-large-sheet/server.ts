// Dynamic pages for BiDi measurements. The golden page still uses static files.
const requests = new WeakMap<Bun.Server<undefined>, number>();

export default async function handle(request: Request, server: Bun.Server<undefined>) {
  const { pathname, search } = new URL(request.url);
  if (pathname === "/cascade") {
    return new Response(`<!doctype html><style>
      @import url('/import.css');
      @layer base, top;
      @layer top { .layer { display:none } }
      @layer base { .layer { display:block } }
      .local { display:block }
      </style><p class="local">Local</p><p class="import">Imported</p><p class="layer">Layer</p>`, {
      headers: { "Content-Type": "text/html" },
    });
  }
  if (pathname === "/import.css") {
    return new Response(".local, .import { display:none }", { headers: { "Content-Type": "text/css" } });
  }
  if (pathname === "/focus") {
    const rule = search === "?dependent" ? "button:focus + span {display:none}"
      : search === "?unrelated" ? "input:focus { display:none }" : "";
    const rows = "<p>Row</p>".repeat(700);
    return new Response(`<!doctype html><style>button { width:100px } ${rule}</style>
      <button>First</button><span>Marker</span><button>Second</button>${rows}`, {
      headers: { "Content-Type": "text/html" },
    });
  }
  if (pathname === "/selectors") {
    const count = search === "?small" ? 2 : 256;
    const rules = Array.from({ length: count }, (_, i) =>
      `.absent${i} a, .other${i} a { color: red }`).join("\n");
    const classes = Array.from({ length: count }, (_, i) => "other" + i).join(" ");
    const links = Array.from({ length: 300 }, (_, i) => `<a href="#${i}">Item ${i}</a> `).join("");
    return new Response(`<!doctype html><style>${rules}
      .present a { color: green }
      .present :is(b, i) + a, #original a:not(.keep):first-child,
      aside section:has(b) > a.keep, .missing > a:last-child { display: none }
      </style><div class="${classes}"></div>
      <section class="present" id="original"><a href="#">ID</a><b></b><a href="#">Sibling</a>
      <a class="keep" href="#">Side</a>${links}</section><aside></aside>`, {
      headers: { "Content-Type": "text/html" },
    });
  }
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
