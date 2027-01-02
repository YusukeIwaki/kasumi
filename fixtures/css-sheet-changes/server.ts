// The sheet that stays as it is: many rules, none of which the scripts touch.
const fixed = [".fixed { margin-left: 7px; padding-top: 7px; }"]
  .concat(Array.from({ length: 1000 }, (_, i) => `.f${i} { margin-left: ${(i % 50) + 100}px; }`))
  .join("\n");

// What /changing.css says: another rule each time it is asked for.
let asked = 0;

export default function handle(request: Request) {
  const { pathname } = new URL(request.url);
  if (pathname === "/fixed.css") return new Response(fixed, { headers: { "Content-Type": "text/css" } });
  if (pathname === "/late.css") {
    return new Response("@layer reset { .layered { padding-top: 30px; } } .late { margin-left: 33px; }", {
      headers: { "Content-Type": "text/css" },
    });
  }
  if (pathname === "/changing.css") {
    asked += 1;
    return new Response(`.plain { padding-top: ${asked}px; }`, { headers: { "Content-Type": "text/css" } });
  }
  if (pathname === "/changing") {
    return new Response(`<!doctype html><link rel="stylesheet" href="/changing.css"><p class="plain">Plain</p>`, {
      headers: { "Content-Type": "text/html" },
    });
  }
  return undefined;
}
