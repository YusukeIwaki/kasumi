// What is done with fixtures/cookie-session in tests/bidi/cookie.test.ts.
// Each case starts without cookies, in a new context, and takes its steps one
// after the other; after each step, what the servers received (with which
// Cookie and Sec-Fetch-* headers) and `document.cookie` are noted, and at the
// end of the case the cookies that exist. What Chromium does is recorded in
// cookie.chromium.json by `bun tools/cookie-capture.ts`.

/** Where the one server is reached. All but the last three use TLS. */
export interface Origins {
  /** https://app.example.test */
  app: string;
  /** https://api.example.test: another origin of the same site. */
  api: string;
  /** https://other.test: another site. */
  other: string;
  /** Hosts under a public suffix of two labels, and under a private one. */
  uk: string;
  ukWww: string;
  hostingA: string;
  hostingB: string;
  /** http://plain.example.test: the site of `app`, without TLS. */
  plain: string;
  /** http://127.0.0.1 and http://localhost. */
  loop: string;
  local: string;
}

export interface Env {
  context: string;
  /** Seconds since the epoch. */
  now: number;
}

export type Step =
  /** `browsingContext.navigate` to this URL, waiting for the load. */
  | { go: string }
  /** The body of an async function that runs in the page. What it returns is noted. */
  | { run: string }
  /** A click of the mouse on the element with this id. */
  | { click: string }
  /** A command, whose answer is noted. */
  | { bidi: [string, (env: Env) => Record<string, unknown>] };

const query = (parameters: Record<string, string | string[]>) =>
  Object.entries(parameters)
    .flatMap(([name, values]) => [values].flat().map((value) => `${name}=${encodeURIComponent(value)}`))
    .join("&");
/** A page that sets these cookies. */
const set = (origin: string, ...cookies: string[]): Step => ({ go: `${origin}/set?${query({ c: cookies })}` });
/** A page that shows what it received. */
const echo = (origin: string, path = "/echo"): Step => ({ go: origin + path });
/** A page with a link and a form that lead to `to`, or that loads a script and a style sheet from `sub`. */
const leading = (origin: string, parameters: { to?: string; sub?: string }): Step => ({
  go: `${origin}/echo?${query(parameters)}`,
});
const run = (script: string): Step => ({ run: script });
const command = (method: string, params: Record<string, unknown> | ((env: Env) => Record<string, unknown>) = {}): Step => ({
  bidi: [method, typeof params === "function" ? params : () => params],
});
const text = (value: string) => ({ type: "string", value });

// One cookie of each kind of SameSite.
const KINDS = ["strict=1; SameSite=Strict", "lax=1; SameSite=Lax", "none=1; SameSite=None; Secure", "unset=1"];
const followLink = run(`document.getElementById("link").click()`);
const submitForm = run(`document.querySelector("form").submit()`);

export const cases = (o: Origins): Record<string, Step[]> => ({
  "a cookie goes back to the host it came from": [set(o.app, "a=1", "b=2"), echo(o.app), echo(o.api), echo(o.other)],
  Path: [
    { go: `${o.app}/shop/set?${query({ c: ["plain=1", "deep=1; Path=/shop/cart", "root=1; Path=/", "odd=1; Path=shop", "slash=1; Path=/shop/"] })}` },
    echo(o.app, "/shop/cart/echo"),
    echo(o.app, "/shop/echo"),
    echo(o.app, "/shop"),
    echo(o.app, "/shopping/echo"),
    echo(o.app, "/echo"),
  ],
  Domain: [
    set(
      o.app,
      "host=1",
      "wide=1; Domain=example.test",
      "dot=1; Domain=.example.test",
      "own=1; Domain=app.example.test",
      "foreign=1; Domain=other.test",
      "deeper=1; Domain=deeper.app.example.test",
      "upper=1; Domain=EXAMPLE.test",
      "empty=1; Domain=",
    ),
    echo(o.app),
    echo(o.api),
    echo(o.other),
  ],
  "Domain: not for a public suffix": [
    set(o.uk, "suffix=1; Domain=co.uk", "registered=1; Domain=kasumi-fixture.co.uk", "host=1"),
    echo(o.uk),
    echo(o.ukWww),
    set(o.hostingA, "hosting=1; Domain=github.io", "mine=1"),
    echo(o.hostingA),
    echo(o.hostingB),
    set(o.other, "top=1; Domain=test", "self=1; Domain=other.test"),
    echo(o.other),
    echo(o.app),
  ],
  "Expires and Max-Age": [
    set(
      o.app,
      "session=1",
      "age=1; Max-Age=1000",
      "far=1; Expires=Wed, 01 Jan 2200 00:00:00 GMT",
      "long=1; Max-Age=99999999999999999999",
      "both=1; Max-Age=1000; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
      "past=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
      "zero=1; Max-Age=0",
      "negative=1; Max-Age=-5",
      "unclear=1; Max-Age=soon",
      "loose=1; Expires=01-Jan-2200 00:00:00",
      "nodate=1; Expires=tomorrow",
    ),
    echo(o.app),
    set(o.app, "age=; Max-Age=0", "session=2", "far=2; Expires=Thu, 01 Jan 1970 00:00:00 GMT"),
    echo(o.app),
  ],
  Secure: [
    set(o.plain, "secure=1; Secure", "open=1"),
    echo(o.plain),
    set(o.app, "secure=2; Secure; Domain=example.test", "open=2; Domain=example.test", "kept=1; Secure; Domain=example.test"),
    echo(o.plain),
    // What is not secure cannot take the place of what is.
    set(o.plain, "kept=2; Domain=example.test", "kept=3"),
    echo(o.app),
    echo(o.plain),
  ],
  "Secure on this machine, without TLS": [
    set(o.loop, "secure=1; Secure", "none=1; SameSite=None; Secure", "__Host-x=1; Secure; Path=/"),
    echo(o.loop),
    set(o.local, "secure=1; Secure"),
    echo(o.local),
  ],
  HttpOnly: [
    set(o.app, "hidden=1; HttpOnly", "seen=1"),
    run(`document.cookie = "hidden=2"; document.cookie = "mine=1; HttpOnly"; document.cookie = "seen=2"; return document.cookie;`),
    echo(o.app),
  ],
  "names that begin with __Secure- and __Host-": [
    set(
      o.app,
      "__Secure-a=1",
      "__Secure-b=1; Secure",
      "__Host-a=1; Secure",
      "__Host-b=1; Secure; Path=/",
      "__Host-c=1; Secure; Path=/; Domain=app.example.test",
      "__host-d=1; Path=/",
      "__secure-e=1",
    ),
    echo(o.app),
    set(o.plain, "__Secure-c=1; Secure", "__Secure-d=1"),
    echo(o.plain),
  ],
  "SameSite: what is accepted": [
    set(o.app, "none=1; SameSite=None", "secure=1; SameSite=None; Secure", "odd=1; SameSite=Sideways", "cased=1; samesite=STRICT"),
    echo(o.app),
  ],
  "SameSite: a navigation from another site": [
    set(o.app, ...KINDS),
    leading(o.other, { to: `${o.app}/echo` }),
    followLink,
    leading(o.other, { to: `${o.app}/echo` }),
    submitForm,
    // Asked for by the user, the navigation comes from nowhere.
    echo(o.app),
  ],
  "SameSite: a navigation within the site": [
    set(o.app, ...KINDS),
    leading(o.api, { to: `${o.app}/echo` }),
    followLink,
    leading(o.api, { to: `${o.app}/echo` }),
    submitForm,
  ],
  "SameSite: what a page loads": [
    set(o.app, ...KINDS),
    leading(o.other, { sub: o.app }),
    leading(o.api, { sub: o.app }),
    leading(o.app, { sub: o.app }),
  ],
  "fetch: credentials within the origin": [
    set(o.app, ...KINDS),
    run(`return [await get("/echo?default"), await get("/echo?omit", "omit"), await get("/echo?include", "include")];`),
    run(
      `return [await get("/set?c=" + encodeURIComponent("omitted=1"), "omit"), await get("/set?c=" + encodeURIComponent("kept=1")), document.cookie];`,
    ),
  ],
  "fetch: to another origin of the site": [
    set(o.app, ...KINDS),
    echo(o.api),
    run(`return [await get("${o.app}/echo?default"), await get("${o.app}/echo?include", "include"), await get("${o.app}/echo?omit", "omit")];`),
    run(
      `return [await get("${o.app}/set?c=" + encodeURIComponent("quiet=1")), await get("${o.app}/set?c=" + encodeURIComponent("loud=1; SameSite=Strict"), "include")];`,
    ),
    echo(o.app),
  ],
  "fetch: to another site": [
    set(o.app, ...KINDS),
    echo(o.other),
    run(`return [await get("${o.app}/echo?default"), await get("${o.app}/echo?include", "include")];`),
    run(
      `return [await get("${o.app}/set?c=" + encodeURIComponent("lax=2; SameSite=Lax"), "include"), await get("${o.app}/set?c=" + encodeURIComponent("everywhere=1; SameSite=None; Secure"), "include"), await get("${o.app}/set?c=" + encodeURIComponent("plain=1"), "include")];`,
    ),
    echo(o.app),
  ],
  "redirects carry and set cookies": [
    { go: `${o.app}/redirect?${query({ c: "first=1", to: "/echo" })}` },
    { go: `${o.other}/redirect?${query({ c: "theirs=1", to: `${o.app}/redirect?${query({ c: "second=1; SameSite=Strict", to: `${o.api}/echo` })}` })}` },
    echo(o.app),
    // From a page of another site, by way of the site itself.
    set(o.app, ...KINDS),
    leading(o.other, { to: `${o.api}/redirect?${query({ to: `${o.app}/echo` })}` }),
    followLink,
  ],
  "document.cookie": [
    echo(o.app),
    run(
      `for (const line of ["a=1", "b=2; Path=/echo", "  c  =  3  ", "bare", "=named", "e=x=y", "f=1; Max-Age=0", "g=1; Secure; SameSite=None", "", "h=1;;; Path=/", "i=1; Domain=example.test", "j=1; Domain=other.test", "k=\\"quoted\\"", "l=sp ace", "=", "a=1b; Path=/"]) document.cookie = line;
       return document.cookie;`,
    ),
    run(`document.cookie = "a=; Max-Age=0"; document.cookie = "bare; Max-Age=0"; return [document.cookie, navigator.cookieEnabled];`),
    echo(o.api),
    run(`return document.cookie;`),
  ],
  "what is too long or has control characters": [
    echo(o.app),
    run(
      `document.cookie = "fits=" + "x".repeat(4092);
       document.cookie = "toolong=" + "x".repeat(4090);
       document.cookie = "attribute=1; Path=/" + "p".repeat(1024);
       document.cookie = "tab=a\\tb";
       document.cookie = "control=a\\u0001b";
       document.cookie = "delete=a\\u007fb";
       return document.cookie.length;`,
    ),
  ],
  "Sec-Fetch-User: a click of the user": [
    leading(o.app, { to: `${o.api}/echo` }),
    { click: "link" },
    leading(o.app, { to: `${o.other}/echo` }),
    { click: "post" },
  ],
  "this machine without TLS: 127.0.0.1 and localhost are different sites": [
    set(o.loop, ...KINDS),
    echo(o.local),
    leading(o.local, { to: `${o.loop}/echo`, sub: o.loop }),
    followLink,
  ],
  "a name without TLS gets no Sec-Fetch-*": [set(o.plain, "a=1"), leading(o.plain, { to: `${o.plain}/echo`, sub: o.plain }), followLink],

  "storage.getCookies: filters": [
    set(o.app, "a=1", "b=22; Domain=example.test; Path=/x; Secure; HttpOnly; SameSite=Strict; Max-Age=1000", "c=1; SameSite=Lax", "d=1; SameSite=None; Secure"),
    command("storage.getCookies"),
    command("storage.getCookies", { filter: {} }),
    command("storage.getCookies", { filter: { name: "a" } }),
    command("storage.getCookies", { filter: { value: text("22") } }),
    command("storage.getCookies", { filter: { domain: ".example.test" } }),
    command("storage.getCookies", { filter: { domain: "example.test" } }),
    command("storage.getCookies", { filter: { domain: "app.example.test" } }),
    command("storage.getCookies", { filter: { path: "/x" } }),
    command("storage.getCookies", { filter: { size: 3 } }),
    command("storage.getCookies", { filter: { secure: true } }),
    command("storage.getCookies", { filter: { httpOnly: false } }),
    command("storage.getCookies", { filter: { sameSite: "strict" } }),
    command("storage.getCookies", { filter: { sameSite: "lax" } }),
    command("storage.getCookies", { filter: { sameSite: "none" } }),
    command("storage.getCookies", { filter: { secure: true, httpOnly: false } }),
  ],
  "storage.getCookies: partitions": [
    set(o.app, "a=1"),
    echo(o.other),
    command("storage.getCookies", ({ context }) => ({ partition: { type: "context", context } })),
    command("storage.getCookies", { partition: { type: "storageKey" } }),
    command("storage.getCookies", { partition: { type: "storageKey", userContext: "default" } }),
    command("storage.getCookies", { partition: { type: "storageKey", sourceOrigin: o.app } }),
    command("storage.getCookies", { partition: { type: "context", context: "nowhere" } }),
  ],
  "storage.setCookie": [
    command("storage.setCookie", { cookie: { name: "plain", value: text("1"), domain: "app.example.test" } }),
    command("storage.setCookie", { cookie: { name: "wide", value: text("1"), domain: ".example.test" } }),
    command("storage.setCookie", ({ now }) => ({
      cookie: { name: "full", value: text("1"), domain: "app.example.test", path: "/echo", httpOnly: true, secure: true, sameSite: "strict", expiry: now + 1000 },
    })),
    command("storage.setCookie", { cookie: { name: "lax", value: text("1"), domain: "app.example.test", sameSite: "lax" } }),
    command("storage.setCookie", { cookie: { name: "none", value: text("1"), domain: "app.example.test", sameSite: "none", secure: true } }),
    command("storage.setCookie", { cookie: { name: "plain", value: text("2"), domain: "app.example.test" } }),
    echo(o.app),
    echo(o.api),
    run(`return document.cookie;`),
  ],
  "storage.setCookie: what is refused, and what is not": [
    command("storage.setCookie", { cookie: { name: "a", value: text("1"), domain: "app.example.test", sameSite: "sometimes" } }),
    command("storage.setCookie", { cookie: { name: "__Host-a", value: text("1"), domain: "app.example.test" } }),
    command("storage.setCookie", { cookie: { name: "__Secure-a", value: text("1"), domain: "app.example.test" } }),
    command("storage.setCookie", ({ now }) => ({ cookie: { name: "gone", value: text("1"), domain: "app.example.test", expiry: now - 1000 } })),
  ],
  "storage.deleteCookies": [
    set(o.app, "a=1", "b=1; Domain=example.test", "c=1; Path=/x", "d=1; Secure"),
    command("storage.deleteCookies", { filter: { name: "a" } }),
    command("storage.getCookies"),
    command("storage.deleteCookies", { filter: { domain: ".example.test" } }),
    command("storage.deleteCookies", { filter: { secure: true, path: "/x" } }),
    command("storage.deleteCookies", { partition: { type: "storageKey", sourceOrigin: o.app } }),
    command("storage.getCookies"),
    command("storage.deleteCookies"),
    command("storage.getCookies"),
  ],
});
