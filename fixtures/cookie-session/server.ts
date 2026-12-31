// A site with a session: signing in sets a cookie, and the account page is
// shown only to who carries it. Besides that, the server sets whatever
// cookies it is asked to and records what every request carried, for the
// tests that compare kasumi's handling of cookies with Chromium's
// (tests/bidi/cookie.test.ts).

export const received: {
  /** The host the request named, without the port. */
  host: string;
  method: string;
  target: string;
  /** The Cookie header, and the Sec-Fetch-* ones as "site mode dest user". */
  cookie: string;
  fetch: string;
}[] = [];

const escape = (text: string) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll('"', "&quot;");

const page = (title: string, body: string) =>
  new Response(
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${escape(title)}</title>` +
      `<style>body { font: 16px/1.5 sans-serif; margin: 24px; } label { display: block; margin: 8px 0; }</style>` +
      `</head><body>${body}</body></html>`,
    { headers: { "Content-Type": "text/html; charset=utf-8" } },
  );

const redirect = (to: string) => new Response(null, { status: 302, headers: { Location: to } });

const USERS: Record<string, string> = { mika: "tea-time" };
const sessions = new Map<string, string>();

const cookiesOf = (request: Request) =>
  new Map(
    (request.headers.get("cookie") ?? "")
      .split("; ")
      .filter(Boolean)
      .map((pair) => pair.split("=", 2) as [string, string]),
  );

const loginPage = (message = "") =>
  page(
    "Sign in",
    `<h1>Sign in</h1>${message && `<p role="alert">${escape(message)}</p>`}` +
      `<form method="post" action="/login">` +
      `<label>User name <input name="user" autocomplete="username"></label>` +
      `<label>Password <input name="password" type="password" autocomplete="current-password"></label>` +
      `<button>Sign in</button></form>`,
  );

export default async (request: Request): Promise<Response | undefined> => {
  const url = new URL(request.url);
  if (url.pathname === "/favicon.ico") return new Response(null, { status: 404 });
  const header = (name: string) => request.headers.get(name) ?? "-";
  received.push({
    host: url.hostname,
    method: request.method,
    target: url.pathname + url.search,
    cookie: request.headers.get("cookie") ?? "",
    fetch: ["site", "mode", "dest", "user"].map((name) => header(`sec-fetch-${name}`)).join(" "),
  });

  // The session.
  const user = sessions.get(cookiesOf(request).get("session") ?? "");
  switch (`${request.method} ${url.pathname}`) {
    case "GET /":
      return redirect(user ? "/account" : "/login");
    case "GET /login":
      return loginPage();
    case "POST /login": {
      const form = new URLSearchParams(await request.text());
      const name = form.get("user") ?? "";
      if (USERS[name] === undefined || USERS[name] !== form.get("password")) {
        return loginPage("The user name or the password is wrong.");
      }
      const id = `s${sessions.size + 1}-${name}`;
      sessions.set(id, name);
      return new Response(null, {
        status: 303,
        headers: { Location: "/account", "Set-Cookie": `session=${id}; Path=/; HttpOnly; SameSite=Lax` },
      });
    }
    case "GET /account":
      if (!user) return redirect("/login");
      return page(
        "Account",
        `<h1>Account</h1><p>Signed in as <strong>${escape(user)}</strong>.</p>` +
          `<p><a href="/orders">Orders</a></p>` +
          `<form method="post" action="/logout"><button>Sign out</button></form>`,
      );
    case "GET /orders":
      if (!user) return redirect("/login");
      return page(
        "Orders",
        `<h1>Orders of ${escape(user)}</h1><ul><li>Green tea, 100 g</li><li>A teapot</li></ul>` +
          `<p><a href="/account">Account</a></p>`,
      );
    case "POST /logout":
      sessions.delete(cookiesOf(request).get("session") ?? "");
      return new Response(null, {
        status: 303,
        headers: { Location: "/login", "Set-Cookie": "session=; Path=/; Max-Age=0" },
      });
  }

  // What the comparison with Chromium uses. Any origin may read the answers,
  // with cookies.
  const headers = new Headers({ "Content-Type": "text/html; charset=utf-8" });
  const origin = request.headers.get("origin");
  if (origin !== null) {
    headers.set("Access-Control-Allow-Origin", origin);
    headers.set("Access-Control-Allow-Credentials", "true");
  }
  for (const line of url.searchParams.getAll("c")) headers.append("Set-Cookie", line);
  const last = url.pathname.split("/").pop();
  if (last === "redirect") {
    headers.set("Location", url.searchParams.get("to")!);
    return new Response(null, { status: 302, headers });
  }
  if (last === "asset.js") {
    headers.set("Content-Type", "text/javascript");
    return new Response("window.assetLoaded = true;", { headers });
  }
  if (last === "asset.css") {
    headers.set("Content-Type", "text/css");
    return new Response("body { color: #123; }", { headers });
  }
  if (last === "set" || last === "echo") {
    // A page that leads elsewhere, the ways a page can: a link, a form that
    // posts, and things it needs from there.
    const to = url.searchParams.get("to");
    const sub = url.searchParams.get("sub");
    const body =
      `<h1>Cookies</h1><p id="cookie">${escape(request.headers.get("cookie") ?? "")}</p>` +
      (to ? `<a id="link" href="${escape(to)}">Go</a><form method="post" action="${escape(to)}"><button id="post">Post</button></form>` : "") +
      (sub ? `<link rel="stylesheet" href="${escape(sub)}/asset.css"><script src="${escape(sub)}/asset.js"></script>` : "");
    const response = page("Cookies", body);
    headers.forEach((value, name) => {
      if (name !== "set-cookie") response.headers.set(name, value);
    });
    for (const line of url.searchParams.getAll("c")) response.headers.append("Set-Cookie", line);
    return response;
  }
  return undefined;
};
