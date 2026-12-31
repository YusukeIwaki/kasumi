// Inputs for tests/bidi/url.test.ts. What Chromium does with each of them is
// recorded in url.chromium.json by `bun tools/url-capture.ts`.
//
// "{origin}" and "{port}" stand for the test server.
//
// Not covered, because kasumi does not support them yet: non-ASCII hosts
// (IDNA), IPv6 literals, URLs with credentials, and schemes other than http.

/** URLs given to browsingContext.navigate. */
export const NAVIGATE = [
  "{origin}",
  "{origin}?q",
  "{origin}#f",
  "{origin}/?",
  "{origin}/#",
  "{origin}/日本 語?q=あ'\"<>#フ ラ",
  "{origin}/a/./b/../c",
  "{origin}/a/%2e%2E/b",
  "{origin}/a/b/..",
  "{origin}/a/b/.",
  "{origin}/../../up",
  "HTTP://127.0.0.1:{port}/Upper?Q=1",
  "  {origin}/trim  ",
  "{origin}/ta\tb\nnl",
  "{origin}\\back\\slash?a\\b",
  "http:\\\\127.0.0.1:{port}/backslash-authority",
  "http:/127.0.0.1:{port}/one-slash",
  "http:127.0.0.1:{port}/no-slash",
  "http:////127.0.0.1:{port}/many-slashes",
  "{origin}/%7Etilde/%zz/100%",
  "{origin}/path{curly}^`|[]?{curly}^`|[]#{curly}^`|[]",
  "{origin}/semi;colon=1,2+3 4?a=b+c d&e=%20",
  "{origin}//double//slash//",
  "http://127.1:{port}/short-ipv4",
  "http://0x7f.0.0.1:{port}/hex-ipv4",
  "http://2130706433:{port}/number-ipv4",
  "http://127.0.0.1.:{port}/trailing-dot",
  "http://%31%32%37.0.0.1:{port}/encoded-host",
  "about:blank",
  // Not resolved against the current document.
  "c/d",
  "/abs",
  "?q",
  "#f",
  "",
  // Not URLs.
  "http://",
  "http://127.0.0.1:99999/",
  "http://127.0.0.1:port/",
  "http://exa mple/",
  "http://1.2.3.4.5/",
  "http://256.0.0.1/",
  "://x",
];

/** The document the references below are resolved against. */
export const BASE = "/base/dir/page.html?bq=1#bf";

/** Values of `<script src>` in that document. */
export const REFERENCES = [
  "/news/2",
  "radar.html?frame=3",
  "../x",
  "../../../x",
  "//127.0.0.1:{port}/protocol-relative",
  "?only=query",
  "./",
  "..",
  "sub/./a/../b",
  "日本語.js?あ",
  "a b.js",
  "\\backslash",
  "http:scheme-relative",
  "http:/scheme-absolute-path",
  "  spaced.js  ",
  "x.js#fragment",
  "%E3%81%82.js",
  "a?b?c",
  ";param",
  "{origin}/absolute?x#y",
];

/**
 * Expressions evaluated by a script in a document at `{origin}/base/dir/page.html`:
 * the `URL` class. `parts(url)` lists every part of a URL, and
 * `set(href, name, value)` the parts after one of them is set.
 *
 * Not covered, as above: non-ASCII hosts, IPv6 literals and `file:`. Nor a
 * space in a host: Chromium takes `new URL("http://exa mple/")` as
 * `http://exa%20mple/`, although it refuses to navigate there and the URL
 * Standard says it is not a URL. kasumi refuses both.
 */
export const SCRIPT = [
  // Parsing and serializing.
  `parts(new URL("http://a/b#"))`,
  `parts(new URL("http://a/b?"))`,
  `parts(new URL("http://a/b?#"))`,
  `parts(new URL("HTTP://EXAMPLE.com:80/a b/%7e?q=1 2#x y"))`,
  `parts(new URL("https://example.com:443/"))`,
  `parts(new URL("https://example.com:8443"))`,
  `parts(new URL("http://user:pa ss@example.com/"))`,
  `parts(new URL("http://user@example.com/"))`,
  `parts(new URL("http://example.com/a/./b/../c?x=1&y=%20#top"))`,
  `parts(new URL("ws://example.com:80/socket"))`,
  `parts(new URL("ftp://example.com:21/file"))`,
  `parts(new URL("about:blank"))`,
  `parts(new URL("mailto:someone@example.com?subject=a b"))`,
  `parts(new URL("data:text/plain,a b#c d"))`,
  `parts(new URL("javascript:alert(1)"))`,
  `parts(new URL("custom://Host:99/Path?Q#F"))`,
  `parts(new URL("custom:/only/path"))`,
  `parts(new URL("blob:http://example.com/1234-5678"))`,
  `parts(new URL("  http://example.com/trim  "))`,
  // Against a base.
  `parts(new URL("c/d?e#f", "http://a/b/x?y#z"))`,
  `parts(new URL("../up", "http://a/b/c/d"))`,
  `parts(new URL("//other/p", "https://a/b"))`,
  `parts(new URL("?q", "http://a/b?old#h"))`,
  `parts(new URL("#h", "http://a/b?q"))`,
  `parts(new URL("", "http://a/b?q#h"))`,
  `parts(new URL("/abs", new URL("http://a/b/c")))`,
  `parts(new URL("http://full/", "http://a/b"))`,
  `parts(new URL("x", "about:blank"))`,
  `parts(new URL("x", "mailto:a@b"))`,
  `parts(new URL("#f", "mailto:a@b"))`,
  `parts(new URL("rel", location.href))`,
  // Not URLs.
  `new URL("http://[").href`,
  `new URL("relative").href`,
  `new URL("/abs").href`,
  `new URL("x", "relative-base").href`,
  `new URL("http://a:99999/").href`,
  `new URL("").href`,
  `new URL().href`,
  `URL("http://a/")`,
  // Conversions.
  `[String(new URL("http://a/b")), JSON.stringify({ u: new URL("http://a/b") }), new URL("http://a/b") + ""]`,
  `[URL.canParse("http://a/"), URL.canParse("x"), URL.canParse("x", "http://a/"), URL.parse("x"), URL.parse("x", "http://a/").href]`,
  `Object.keys(new URL("http://a/"))`,
  // Setters.
  `set("http://a/b", "hash", "z")`,
  `set("http://a/b#old", "hash", "#new one")`,
  `set("http://a/b#old", "hash", "")`,
  `set("http://a/b#old", "hash", "#")`,
  `set("http://a/b?q#h", "search", "x=1 2&y=#")`,
  `set("http://a/b?q#h", "search", "?z")`,
  `set("http://a/b?q#h", "search", "")`,
  `set("http://a/b?q#h", "search", "?")`,
  `set("http://a/b?q#h", "pathname", "c d/e?f#g")`,
  `set("http://a/b?q#h", "pathname", "")`,
  `set("http://a/b", "pathname", "/x/../y")`,
  `set("mailto:a@b", "pathname", "c")`,
  `set("http://a:81/b", "port", "8080")`,
  `set("http://a:81/b", "port", "80")`,
  `set("http://a:81/b", "port", "")`,
  `set("http://a:81/b", "port", "90x")`,
  `set("http://a:81/b", "port", "x")`,
  `set("http://a:81/b", "port", "99999")`,
  `set("http://a:81/b", "hostname", "EXAMPLE.org")`,
  `set("http://a:81/b", "hostname", "c:82")`,
  `set("http://a:81/b", "hostname", "")`,
  `set("http://a:81/b", "hostname", "x/y")`,
  `set("http://a:81/b", "host", "EXAMPLE.org:82")`,
  `set("http://a:81/b", "host", "example.org")`,
  `set("http://a:81/b", "host", "example.org:80")`,
  `set("http://a:81/b", "host", "")`,
  `set("http://a:81/b", "host", "x/y?z")`,
  `set("mailto:a@b", "host", "c")`,
  `set("http://a/b", "protocol", "https")`,
  `set("http://a/b", "protocol", "HTTPS:rest")`,
  `set("https://a:80/b", "protocol", "http")`,
  `set("http://a/b", "protocol", "custom")`,
  `set("custom://a/b", "protocol", "http")`,
  `set("custom://a/b", "protocol", "other")`,
  `set("http://a/b", "protocol", "1bad")`,
  `set("http://a/b", "username", "me @:/")`,
  `set("http://a/b", "password", "p w@:/")`,
  `set("http://u:p@a/b", "username", "")`,
  `set("http://u:p@a/b", "password", "")`,
  `set("mailto:a@b", "username", "x")`,
  `set("http://a/b?q#h", "href", "https://other/x")`,
  `set("http://a/b", "href", "not a url")`,
  `set("http://a/b", "origin", "http://x")`,
  // searchParams follows the URL, and the URL follows searchParams.
  `(() => { const u = new URL("http://a/b?x=1&y=2#h"); u.searchParams.append("z", "a b&c"); return [u.href, u.search]; })()`,
  `(() => { const u = new URL("http://a/b?x=1&y=2#h"); u.searchParams.delete("x"); u.searchParams.delete("y"); return [u.href, u.search]; })()`,
  `(() => { const u = new URL("http://a/b?x=1"); const p = u.searchParams; u.search = "?k=v&k=w"; return [p.getAll("k"), p === u.searchParams, p.toString()]; })()`,
  `(() => { const u = new URL("http://a/b?x=1"); const p = u.searchParams; u.href = "http://c/d?n=1"; return [p.get("n"), p.get("x")]; })()`,
  `(() => { const u = new URL("http://a/b?b=2&a=1&b=1"); u.searchParams.sort(); u.searchParams.set("a", "9"); return u.href; })()`,
  `(() => { const u = new URL("http://a/b?x=%41+b&y"); return [...u.searchParams].concat([[u.search]]); })()`,
  `(() => { const u = new URL("mailto:a@b?x=1"); u.searchParams.set("x", "2"); return u.href; })()`,
];
