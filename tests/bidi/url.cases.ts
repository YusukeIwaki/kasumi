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
