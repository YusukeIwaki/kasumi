// Documents whose character encoding is declared in different places: a byte
// order mark, the Content-Type header, a meta element. The bytes are always
// UTF-8, except on the /shift-jis routes, which only tests/bidi/encoding.test.ts
// opens: Chromium and kasumi do not agree on those.

const BOM = [0xef, 0xbb, 0xbf];

const page = (title: string, head = "", body = "") =>
  `<!doctype html><html lang="ja"><head>${head}<title>${title}</title></head>` +
  `<body><h1>${title}</h1><p>文字コードの判定: 日本語と “quotes” と emoji 🎈</p>${body}</body></html>`;

function respond(contentType: string, text: string, prefix: number[] = []): Response {
  const bytes = new Uint8Array([...prefix, ...new TextEncoder().encode(text)]);
  return new Response(bytes, { headers: { "Content-Type": contentType } });
}

/** "文字コード" in Shift_JIS. */
const SHIFT_JIS_TEXT = [0x95, 0xb6, 0x8e, 0x9a, 0x83, 0x52, 0x81, 0x5b, 0x83, 0x68];

function shiftJis(contentType: string, head: string): Response {
  const encoder = new TextEncoder();
  const before = encoder.encode(
    `<!doctype html><html lang="ja"><head>${head}<title>Shift_JIS</title></head><body><p>`,
  );
  const after = encoder.encode("</p></body></html>");
  return new Response(new Uint8Array([...before, ...SHIFT_JIS_TEXT, ...after]), {
    headers: { "Content-Type": contentType },
  });
}

export default (request: Request): Response | undefined => {
  switch (new URL(request.url).pathname) {
    case "/utf8-bom":
      return respond("text/html", page("BOM だけ"), BOM);
    case "/bom-over-header":
      // The byte order mark wins over the header.
      return respond("text/html; charset=Shift_JIS", page("BOM とヘッダー"), BOM);
    case "/header-charset":
      return respond("text/html; charset=utf-8", page("ヘッダーだけ"));
    case "/header-quoted":
      return respond('text/html; boundary=x; CHARSET="UTF-8"', page("引用符つきのヘッダー"));
    case "/meta-charset":
      return respond("text/html", page("meta charset", '<meta charset="utf-8">'));
    case "/meta-http-equiv":
      return respond(
        "text/html",
        page(
          "meta http-equiv",
          '<meta http-equiv="Content-Type" content="text/html; charset=utf-8">',
        ),
      );
    case "/meta-after-comment":
      return respond(
        "text/html",
        page(
          "コメントのあとの meta",
          '<!-- <meta charset="shift_jis"> --><link rel="x" title="charset=shift_jis"><META  CHARSET = UTF-8 >',
        ),
      );
    case "/header-over-meta":
      // The header wins over the meta element.
      return respond(
        "text/html; charset=utf-8",
        page("ヘッダーと meta", '<meta charset="shift_jis">'),
      );
    case "/stylesheet-bom":
      return respond(
        "text/html; charset=utf-8",
        page(
          "BOM つきのスタイルシート",
          '<link rel="stylesheet" href="/bom.css">',
          '<p class="hidden">このスタイルシートの最初の規則で隠れる</p>',
        ),
      );
    case "/bom.css":
      return respond("text/css", ".hidden { display: none; }", BOM);

    case "/shift-jis-header":
      return shiftJis("text/html; charset=Shift_JIS", "");
    case "/shift-jis-meta":
      return shiftJis("text/html", '<meta charset="Shift_JIS">');
    case "/shift-jis-stylesheet":
      return respond(
        "text/html; charset=utf-8",
        page("Shift_JIS のスタイルシート", '<link rel="stylesheet" href="/shift-jis.css">'),
      );
    case "/shift-jis.css":
      return respond("text/css; charset=shift_jis", "p { color: green; }");
    case "/utf16-meta":
      // A meta element cannot be read as ASCII in a UTF-16 document, so this means UTF-8.
      return respond("text/html", page("meta の UTF-16", '<meta charset="utf-16">'));
  }
};
