// Scripts for tests/bidi/fetch.test.ts. Each one runs in a page of origin A
// and returns something that describes what happened. What Chromium returns,
// and which requests its servers then have seen, is recorded in
// fetch.chromium.json by `bun tools/fetch-capture.ts`.
//
// In a script, `A` and `B` are the two origins (B is another origin than the
// page's), `api(origin, options)` is the URL of an endpoint that answers as
// `options` say (tests/support/fetch_probe.ts), and `outcome(promise)`
// describes the response or the error a fetch ends with.
//
// `redirect(origin, to, options)` is the URL of an endpoint that redirects to
// `to`.
//
// `stream(id, parts)` is the URL of a response that sends its first part at
// once and each further one when `release(id)` is called. `xhr(method, url,
// options)` sends an XMLHttpRequest and describes how it went.
//
// Cookies are compared in cookie.cases.ts.

export const CASES: Record<string, string> = {
  // ---- The same origin ----
  "same origin: GET": `return outcome(fetch(api(A, {})));`,
  "same origin: a relative URL": `return outcome(fetch("/api?relative=1"));`,
  "same origin: all response headers are readable": `
    return outcome(fetch(api(A, { xheader: "seen" })));`,
  "same origin: POST with a string body": `
    return outcome(fetch(api(A, {}), { method: "POST", body: "hello" }));`,
  "same origin: POST with JSON and a custom header": `
    return outcome(fetch(api(A, {}), {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Custom": "1" },
      body: JSON.stringify({ a: 1 }),
    }));`,
  "same origin: POST with URLSearchParams": `
    return outcome(fetch(api(A, {}), { method: "POST", body: new URLSearchParams({ q: "a b", r: "é" }) }));`,
  "same origin: PUT and DELETE": `
    return [
      await outcome(fetch(api(A, {}), { method: "PUT", body: "x" })),
      await outcome(fetch(api(A, {}), { method: "delete" })),
    ];`,
  "same origin: HEAD": `return outcome(fetch(api(A, {}), { method: "HEAD" }));`,
  "same origin: status 404": `return outcome(fetch(api(A, { status: 404 })));`,
  "same origin: status 204": `return outcome(fetch(api(A, { status: 204 })));`,
  // A method that is not one of the standard ones is sent as written, but
  // what a server makes of "patch" depends on the server (and on the version
  // of Bun that runs these), so it is not among the cases.
  "same origin: a standard method is sent in upper case": `
    return outcome(fetch(api(A, {}), { method: "post", body: "x" }));`,
  "same origin: headers a script may not set are left out": `
    return outcome(fetch(api(A, {}), {
      headers: { Origin: "http://evil.test", Referer: "http://evil.test/", "Sec-Custom": "1", "X-Custom": "kept" },
    }));`,
  "same origin: json()": `
    const response = await fetch(api(A, {}));
    return (await response.json()).method;`,
  "same origin: a body can be read once": `
    const response = await fetch(api(A, {}));
    const used = [response.bodyUsed];
    await response.text();
    used.push(response.bodyUsed);
    return [used, await response.text().then(() => "read twice", (error) => error.name)];`,
  "same origin: clone()": `
    const response = await fetch(api(A, {}));
    const copy = response.clone();
    return [(await response.text()) === (await copy.text()), copy.status, copy.url === response.url];`,

  // ---- Another origin, with CORS ----
  "cross origin: no Access-Control-Allow-Origin": `return outcome(fetch(api(B, {})));`,
  "cross origin: Access-Control-Allow-Origin: *": `
    return outcome(fetch(api(B, { acao: "*", xheader: "hidden" })));`,
  "cross origin: Access-Control-Allow-Origin names the page's origin": `
    return outcome(fetch(api(B, { acao: A })));`,
  "cross origin: Access-Control-Allow-Origin names another origin": `
    return outcome(fetch(api(B, { acao: "http://other.test" })));`,
  "cross origin: Access-Control-Expose-Headers": `
    return outcome(fetch(api(B, { acao: "*", xheader: "shown", aceh: "X-Custom" })));`,
  "cross origin: Access-Control-Expose-Headers: *": `
    return outcome(fetch(api(B, { acao: "*", xheader: "shown", aceh: "*" })));`,
  "cross origin: status 500 with CORS headers": `
    return outcome(fetch(api(B, { acao: "*", status: 500 })));`,
  "cross origin: POST of text needs no preflight": `
    return outcome(fetch(api(B, { acao: "*" }), { method: "POST", body: "plain" }));`,
  "cross origin: POST of JSON asks first": `
    return outcome(fetch(api(B, { acao: "*", acah: "content-type" }), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    }));`,
  "cross origin: a header the preflight does not allow": `
    return outcome(fetch(api(B, { acao: "*" }), { headers: { "X-Custom": "1" } }));`,
  "cross origin: several custom headers are asked for sorted": `
    return outcome(fetch(api(B, { acao: "*", acah: "x-b, X-A, content-type" }), {
      method: "POST",
      headers: { "X-B": "2", "x-a": "1", "Content-Type": "application/json" },
      body: "{}",
    }));`,
  "cross origin: Access-Control-Allow-Headers: *": `
    return outcome(fetch(api(B, { acao: "*", acah: "*" }), { headers: { "X-Custom": "1" } }));`,
  "cross origin: Access-Control-Allow-Headers: * with Authorization": `
    return outcome(fetch(api(B, { acao: "*", acah: "*" }), { headers: { Authorization: "Bearer x" } }));`,
  "cross origin: Authorization allowed by name": `
    return outcome(fetch(api(B, { acao: "*", acah: "authorization" }), { headers: { Authorization: "Bearer x" } }));`,
  "cross origin: PUT allowed by Access-Control-Allow-Methods": `
    return outcome(fetch(api(B, { acao: "*", acam: "PUT" }), { method: "PUT", body: "x" }));`,
  "cross origin: PUT not allowed": `
    return outcome(fetch(api(B, { acao: "*" }), { method: "PUT", body: "x" }));`,
  "cross origin: DELETE with Access-Control-Allow-Methods: *": `
    return outcome(fetch(api(B, { acao: "*", acam: "*" }), { method: "DELETE" }));`,
  "cross origin: a preflight without Access-Control-Allow-Origin": `
    return outcome(fetch(api(B, { acao: "*", pacao: "none", acam: "PUT" }), { method: "PUT" }));`,
  "cross origin: a preflight answered with 404": `
    return outcome(fetch(api(B, { acao: "*", acam: "PUT", pstatus: 404 }), { method: "PUT" }));`,
  "cross origin: the answer to a preflight is remembered": `
    const url = api(B, { acao: "*", acam: "PUT", maxage: 60 });
    return [await outcome(fetch(url, { method: "PUT" })), await outcome(fetch(url, { method: "PUT" }))];`,
  "cross origin: a simple header value that is too long asks first": `
    return outcome(fetch(api(B, { acao: "*", acah: "accept" }), { headers: { Accept: "a".repeat(129) } }));`,

  // ---- Credentials ----
  "credentials include: * is not enough": `
    return outcome(fetch(api(B, { acao: "*" }), { credentials: "include" }));`,
  "credentials include: the origin without Access-Control-Allow-Credentials": `
    return outcome(fetch(api(B, { acao: A }), { credentials: "include" }));`,
  "credentials include: the origin with Access-Control-Allow-Credentials": `
    return outcome(fetch(api(B, { acao: A, acac: "true" }), { credentials: "include" }));`,

  // ---- Other modes ----
  "no-cors: the response is opaque": `
    return outcome(fetch(api(B, { xheader: "hidden" }), { mode: "no-cors" }));`,
  "no-cors: only simple headers are sent": `
    return outcome(fetch(api(B, {}), {
      mode: "no-cors",
      method: "POST",
      headers: { "X-Custom": "1", "Content-Type": "application/json", "Accept-Language": "ja" },
      body: "{}",
    }));`,
  "no-cors: PUT is refused": `
    return outcome(fetch(api(B, {}), { mode: "no-cors", method: "PUT" }));`,
  "same-origin mode: another origin is refused": `
    return outcome(fetch(api(B, { acao: "*" }), { mode: "same-origin" }));`,

  // ---- Redirects ----
  "redirect: to the same origin": `return outcome(fetch(redirect(A, api(A, {}))));`,
  "redirect: a relative Location": `return outcome(fetch(redirect(A, "api?relative=1")));`,
  "redirect: a chain": `
    return outcome(fetch(redirect(A, redirect(A, redirect(A, api(A, {}), { rstatus: 307 }), { rstatus: 301 }))));`,
  "redirect: 301 turns POST into GET": `
    return outcome(fetch(redirect(A, api(A, {}), { rstatus: 301 }), { method: "POST", body: "x" }));`,
  "redirect: 302 turns POST into GET": `
    return outcome(fetch(redirect(A, api(A, {})), { method: "POST", body: "x", headers: { "X-Custom": "kept" } }));`,
  "redirect: 302 keeps PUT": `
    return outcome(fetch(redirect(A, api(A, {})), { method: "PUT", body: "x" }));`,
  "redirect: 303 turns PUT into GET": `
    return outcome(fetch(redirect(A, api(A, {}), { rstatus: 303 }), { method: "PUT", body: "x" }));`,
  "redirect: 307 keeps POST and its body": `
    return outcome(fetch(redirect(A, api(A, {}), { rstatus: 307 }), { method: "POST", body: "kept" }));`,
  "redirect: 308 keeps POST and its body": `
    return outcome(fetch(redirect(A, api(A, {}), { rstatus: 308 }), { method: "POST", body: "kept" }));`,
  "redirect: to another origin that allows it": `
    return outcome(fetch(redirect(A, api(B, { acao: "*" }))));`,
  "redirect: to another origin that does not allow it": `
    return outcome(fetch(redirect(A, api(B, {}))));`,
  "redirect: from another origin, which has to allow the redirect too": `
    return [
      await outcome(fetch(redirect(B, api(B, { acao: "*" })))),
      await outcome(fetch(redirect(B, api(B, { acao: "*" }), { acao: "*" }))),
    ];`,
  "redirect: from another origin back to the page's": `
    return [
      await outcome(fetch(redirect(B, api(A, { acao: "*" }), { acao: "*" }))),
      await outcome(fetch(redirect(B, api(A, { acao: A }), { acao: "*" }))),
      await outcome(fetch(redirect(B, api(A, {}), { acao: "*" }))),
    ];`,
  "redirect: Authorization does not follow to another origin": `
    return outcome(fetch(redirect(A, api(B, { acao: "*", acah: "authorization" })), { headers: { Authorization: "Bearer x" } }));`,
  "redirect: to another origin with a request that needs a preflight": `
    return outcome(fetch(redirect(A, api(B, { acao: "*", acah: "x-custom" })), { headers: { "X-Custom": "1" } }));`,
  "redirect: in no-cors mode": `
    return outcome(fetch(redirect(A, api(B, {})), { mode: "no-cors" }));`,
  "redirect: in same-origin mode": `
    return outcome(fetch(redirect(A, api(B, { acao: "*" })), { mode: "same-origin" }));`,
  "redirect: endlessly": `
    return outcome(fetch(redirect(A, "itself")));`,
  "redirect: a Location that is not a URL": `return outcome(fetch(redirect(A, "http://")));`,
  "redirect: with redirect: error": `
    return outcome(fetch(redirect(A, api(A, {})), { redirect: "error" }));`,
  "redirect: with redirect: manual": `
    return outcome(fetch(redirect(A, api(A, {})), { redirect: "manual" }));`,
  "redirect: a status that is not a redirect, with a Location": `
    return outcome(fetch(redirect(A, api(A, {}), { rstatus: 300 })));`,

  // ---- Aborting ----
  "abort: before the response": `
    const controller = new AbortController();
    const result = outcome(fetch(api(A, { ms: 300 }), { signal: controller.signal }));
    setTimeout(() => controller.abort(), 30);
    return result;`,
  "abort: with a reason": `
    const controller = new AbortController();
    controller.abort("my reason");
    return fetch(api(A, {}), { signal: controller.signal }).then(() => "resolved", (reason) => reason);`,
  "abort: an aborted signal sends nothing": `
    return outcome(fetch(api(A, {}), { signal: AbortSignal.abort() }));`,
  "abort: AbortSignal.timeout": `
    return outcome(fetch(api(A, { ms: 300 }), { signal: AbortSignal.timeout(30) }));`,
  "abort: the signal's event and state": `
    const controller = new AbortController();
    const seen = [];
    controller.signal.onabort = (event) => seen.push("onabort " + event.type);
    controller.signal.addEventListener("abort", () => seen.push("listener " + controller.signal.aborted));
    controller.abort();
    controller.abort();
    return [seen, controller.signal.reason.name, controller.signal.reason instanceof DOMException];`,

  // ---- What cannot be asked for ----
  "invalid: GET with a body": `return outcome(fetch(api(A, {}), { body: "x" }));`,
  "invalid: a URL that cannot be parsed": `return outcome(fetch("http://"));`,
  "invalid: a scheme that cannot be fetched": `return outcome(fetch("about:blank"));`,
  "invalid: a forbidden method": `return outcome(fetch(api(A, {}), { method: "TRACE" }));`,
  "invalid: a header name": `return outcome(fetch(api(A, {}), { headers: { "a b": "1" } }));`,

  // ---- The classes on their own ----
  "Headers": `
    const headers = new Headers({ "X-B": "2", accept: "a" });
    headers.append("x-b", "3");
    headers.append("X-A", " padded ");
    headers.set("Zed", "z");
    headers.delete("ACCEPT");
    return [[...headers], headers.get("x-b"), headers.get("missing"), headers.has("X-A"), [...headers.keys()]];`,
  "Headers from pairs and from Headers": `
    const first = new Headers([["a", "1"], ["A", "2"]]);
    const second = new Headers(first);
    second.set("a", "3");
    return [[...first], [...second]];`,
  "Request": `
    const request = new Request("/path?x=1#frag", { method: "post", body: "text", headers: { "X-A": "1" } });
    const copy = new Request(request, { method: "PUT" });
    return [
      request.url.replace(A, "{A}"), request.method, request.mode, request.credentials,
      [...request.headers], copy.method, [...copy.headers], request.signal instanceof AbortSignal,
      // The copy has taken the body.
      request.bodyUsed, await copy.text(), await request.text().then(() => "read", (error) => error.name),
    ];`,
  "Response": `
    const response = new Response("body text", { status: 201, statusText: "Made", headers: { "X-A": "1" } });
    const plain = new Response();
    return [
      response.status, response.ok, response.statusText, response.type, response.url, [...response.headers],
      await response.text(), plain.status, await plain.text(), [...plain.headers],
    ];`,
  "Response.json and Response.error": `
    const response = Response.json({ a: [1, 2] }, { status: 202 });
    const error = Response.error();
    return [response.status, [...response.headers], await response.json(), error.type, error.status, error.ok];`,
  "Response: a status out of range": `
    try { new Response("", { status: 99 }); return "made"; } catch (error) { return error.name; }`,
  "fetch is a function and the classes are constructors": `
    return [typeof fetch, typeof Headers, typeof Request, typeof Response, typeof AbortController, typeof AbortSignal];`,

  // ---- Bytes ----
  "bytes: a Uint8Array, an ArrayBuffer and a DataView as the body": `
    const bytes = new Uint8Array([0, 1, 2, 127, 128, 255]);
    return [
      await outcome(fetch(api(A, {}), { method: "POST", body: bytes })),
      await outcome(fetch(api(A, {}), { method: "POST", body: bytes.buffer })),
      await outcome(fetch(api(A, {}), { method: "POST", body: new DataView(bytes.buffer, 1, 3) })),
      await outcome(fetch(api(A, {}), { method: "POST", body: new Uint16Array([0x4142, 0x4344]) })),
    ];`,
  "bytes: a Blob as the body, with a type and without": `
    return [
      await outcome(fetch(api(A, {}), { method: "POST", body: new Blob(["a,b\\n1,2\\n"], { type: "text/csv" }) })),
      await outcome(fetch(api(A, {}), { method: "POST", body: new Blob([new Uint8Array([255, 0]), "x"]) })),
      await outcome(fetch(api(A, {}), { method: "POST", headers: { "Content-Type": "application/x-mine" }, body: new Blob(["y"], { type: "text/csv" }) })),
    ];`,
  "bytes: arrayBuffer(), bytes() and blob() of a response": `
    const url = api(A, { bytes: "00ff80e38182", type: "application/octet-stream" });
    const blob = await (await fetch(url)).blob();
    return [
      Array.from(new Uint8Array(await (await fetch(url)).arrayBuffer())),
      Array.from(await (await fetch(url)).bytes()),
      [blob.size, blob.type, Array.from(new Uint8Array(await blob.arrayBuffer()))],
      await (await fetch(url)).text(),
    ];`,
  "bytes: text() decodes UTF-8, drops a byte order mark and replaces what is not UTF-8": `
    const text = async (bytes) => Array.from(await (await fetch(api(A, { bytes }))).text(), (c) => c.codePointAt(0).toString(16));
    return [await text("efbbbf41"), await text("41efbbbf42"), await text("e38182f09f9880"), await text("41ff42"), await text("e381"), await text("c0af"), await text("eda080"), await text("f4908080")];`,
  "bytes: a body is read once, whatever way": `
    const response = await fetch(api(A, { bytes: "4142" }));
    const first = await response.arrayBuffer();
    return [first.byteLength, response.bodyUsed, await response.blob().then(() => "read", (error) => error.name)];`,
  "bytes: Request and Response made of bytes": `
    const request = new Request(api(A, {}), { method: "POST", body: new Uint8Array([1, 2, 3]) });
    const copy = request.clone();
    const response = new Response(new Blob(["héllo"], { type: "text/x-greeting" }), { status: 201 });
    const twin = response.clone();
    return [
      request.headers.get("content-type"),
      Array.from(new Uint8Array(await copy.arrayBuffer())),
      Array.from(await request.bytes()),
      response.headers.get("content-type"),
      await response.text(),
      Array.from(await twin.bytes()),
      new Response(new ArrayBuffer(2)).headers.get("content-type"),
      new Response(new URLSearchParams("a=1")).headers.get("content-type"),
      new Response("x").headers.get("content-type"),
    ];`,

  // ---- TextEncoder and TextDecoder ----
  "TextEncoder": `
    const encoder = new TextEncoder();
    const room = new Uint8Array(5);
    return [
      encoder.encoding,
      Array.from(encoder.encode("aé€😀")),
      Array.from(encoder.encode("\\ud800x")),
      Array.from(encoder.encode()),
      encoder.encode("x") instanceof Uint8Array,
      encoder.encodeInto("aé😀", room),
      Array.from(room),
      encoder.encodeInto("😀😀", room),
    ];`,
  "TextDecoder": `
    const bytes = (...values) => new Uint8Array(values);
    const decoder = new TextDecoder();
    const streaming = new TextDecoder();
    const strict = new TextDecoder("utf-8", { fatal: true });
    const attempt = (run) => { try { return run(); } catch (error) { return error.name; } };
    return [
      [decoder.encoding, decoder.fatal, decoder.ignoreBOM, new TextDecoder("UTF8").encoding, new TextDecoder(" utf-8 ").encoding],
      decoder.decode(bytes(0x61, 0xc3, 0xa9, 0xf0, 0x9f, 0x98, 0x80)),
      decoder.decode(bytes(0xef, 0xbb, 0xbf, 0x61)).length,
      new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes(0xef, 0xbb, 0xbf, 0x61)).length,
      Array.from(decoder.decode(bytes(0x61, 0xff, 0xe3, 0x81)), (c) => c.codePointAt(0)),
      decoder.decode(bytes(0x61, 0x62, 0x63).buffer),
      decoder.decode(new DataView(bytes(0x61, 0x62, 0x63).buffer, 1)),
      decoder.decode(),
      [streaming.decode(bytes(0xe3, 0x81), { stream: true }), streaming.decode(bytes(0x82, 0xf0, 0x9f), { stream: true }), streaming.decode(bytes(0x98, 0x80, 0x61), { stream: true }), streaming.decode()],
      Array.from(streaming.decode(bytes(0xe3), { stream: true }) + streaming.decode(), (c) => c.codePointAt(0)),
      attempt(() => strict.decode(bytes(0x61, 0xff))),
      strict.decode(bytes(0x61)),
      attempt(() => new TextDecoder("no-such-encoding")),
    ];`,

  // ---- Blob and File ----
  "Blob": `
    const blob = new Blob(["ab", new Uint8Array([99, 100]), new Blob(["é"]), new Uint8Array([101, 102, 103]).buffer, 7, { toString: () => "!" }], { type: "Text/Plain;Charset=UTF-8" });
    const part = blob.slice(1, 5, "x/y");
    return [
      [blob.size, blob.type, await blob.text(), Array.from(new Uint8Array(await blob.arrayBuffer()))],
      [part.size, part.type, await part.text()],
      [blob.slice(-3).size, await blob.slice(-3).text(), blob.slice(4, 2).size, blob.slice().type, await blob.slice(2).text()],
      [new Blob().size, new Blob().type, new Blob([], { type: "é" }).type, String(blob), blob instanceof Blob],
    ];`,
  "File": `
    const file = new File(["hello"], "greeting.txt", { type: "text/plain", lastModified: 1234 });
    const attempt = (run) => { try { return run(); } catch (error) { return error.name; } };
    return [
      [file.name, file.size, file.type, file.lastModified, await file.text(), file instanceof Blob, String(file)],
      typeof new File([], "x").lastModified,
      [file.slice(0, 2) instanceof File, file.slice(0, 2).size],
      attempt(() => new File(["x"])),
    ];`,

  // ---- FormData ----
  "FormData: the entries": `
    const form = new FormData();
    form.append("a", "1");
    form.append("b", 2);
    form.append("a", "3");
    form.append("file", new Blob(["x"], { type: "text/x" }));
    form.append("named", new Blob(["y"]), "y.txt");
    form.append("kept", new File(["z"], "z.bin"));
    form.append("renamed", new File(["z"], "z.bin", { type: "a/b" }), "other.bin");
    const describe = (value) => (value instanceof File ? ["File", value.name, value.type, value.size] : value);
    const all = [...form].map(([name, value]) => [name, describe(value)]);
    form.set("a", "only");
    form.set("new", "1");
    form.delete("b");
    const seen = [];
    form.forEach((value, name) => seen.push(name));
    return [
      all,
      [form.get("a"), form.getAll("a"), form.get("missing"), form.getAll("missing"), form.has("b"), form.has("new")],
      [...form.keys()],
      [...form.values()].map(describe),
      seen,
      String(form),
    ];`,
  "FormData: from a form element": `
    const form = document.createElement("form");
    form.innerHTML = '<input name="text" value="a b"><input name="off" disabled value="x"><input type="checkbox" name="check" checked><input type="checkbox" name="unchecked">' +
      '<input type="radio" name="radio" value="1"><input type="radio" name="radio" value="2" checked><select name="select"><option>one<option selected>two</select>' +
      '<textarea name="area">line 1\\nline 2</textarea><input value="unnamed"><button name="button" value="pressed">Go</button><input type="hidden" name="hidden" value="h">';
    document.body.append(form);
    const entries = [...new FormData(form)];
    const withButton = [...new FormData(form, form.querySelector("button"))];
    form.remove();
    const attempt = (run) => { try { return run(); } catch (error) { return error.name; } };
    return [entries, withButton, attempt(() => new FormData(document.body))];`,
  "FormData: sent as multipart/form-data": `
    const form = new FormData();
    form.append("plain", "a value");
    form.append("multi\\nline \\"quoted\\"", "one\\ntwo\\r\\nthree\\rfour");
    form.append("unicode é", "日本語");
    form.append("file", new Blob(["file content"], { type: "text/plain" }), "note \\"1\\".txt");
    form.append("untyped", new Blob([new Uint8Array([104, 105])]));
    return [
      await outcome(fetch(api(A, {}), { method: "POST", body: form })),
      await outcome(fetch(api(A, {}), { method: "POST", body: new FormData() })),
      new Request(api(A, {}), { method: "POST", body: form }).headers.get("content-type").replace(/[A-Za-z0-9]{16}$/, ""),
    ];`,
  "FormData: formData() of a response": `
    const describe = async (value) => (value instanceof File ? ["File", value.name, value.type, await value.text()] : value);
    const read = async (response) => {
      try {
        const entries = [];
        for (const [name, value] of await response.formData()) entries.push([name, await describe(value)]);
        return entries;
      } catch (error) {
        return error.name;
      }
    };
    const form = new FormData();
    form.append("a", "1");
    form.append("b", "two\\nlines");
    form.append("f", new Blob(["content"], { type: "text/x-note" }), "n.txt");
    const sent = new Request(api(A, { echo: 1 }), { method: "POST", body: form });
    const type = sent.headers.get("content-type");
    return [
      await read(await fetch(api(A, { echo: 1, type }), { method: "POST", body: form })),
      await read(await fetch(api(A, { echo: 1, type: "application/x-www-form-urlencoded" }), { method: "POST", body: "a=1&b=x+y&a=%C3%A9" })),
      await read(await fetch(api(A, { echo: 1, type: "text/plain" }), { method: "POST", body: "a=1" })),
      await read(new Response(form)),
      await read(new Response(new URLSearchParams("q=1"))),
    ];`,

  // ---- Streams ----
  "stream: the body is read while the response is still being sent": `
    const response = await fetch(stream("a", ["first", "second", "third"]));
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    const next = async () => decoder.decode((await reader.read()).value);
    const parts = [await next()];
    await release("a");
    parts.push(await next());
    await release("a");
    parts.push(await next());
    const end = await reader.read();
    return [response.body instanceof ReadableStream, parts, end.done, end.value === undefined, response.bodyUsed, await reader.closed === undefined];`,
  "stream: text() waits for all of the body": `
    const response = await fetch(stream("a", ["one ", "two ", "three"]));
    let done = false;
    const text = response.text().then((text) => { done = true; return text; });
    await release("a");
    const early = done;
    await release("a");
    return [early, await text, response.bodyUsed];`,
  "stream: a body that is locked or was read cannot be read another way": `
    const attempt = (promise) => promise.then(() => "read", (error) => error.name);
    const response = await fetch(api(A, {}));
    const state = () => [response.body.locked, response.bodyUsed];
    const states = [response.body === response.body, state()];
    const reader = response.body.getReader();
    states.push(state(), await attempt(response.text()));
    const first = await reader.read();
    states.push(state(), first.value instanceof Uint8Array, first.done);
    reader.releaseLock();
    states.push(state(), await attempt(response.text()), await attempt(reader.read()));
    const untouched = await fetch(api(A, {}));
    untouched.body.getReader().releaseLock();
    states.push(await attempt(untouched.json()));
    return states;`,
  "stream: responses without a body": `
    return [
      (await fetch(api(A, { status: 204 }))).body,
      (await fetch(api(A, {}), { method: "HEAD" })).body === null,
      new Response().body,
      new Response(null).body,
      new Response("").body === null,
      new Request(api(A, {})).body,
      new Request(api(A, {}), { method: "POST", body: "x" }).body instanceof ReadableStream,
      (await fetch(api(B, {}), { mode: "no-cors" })).body,
    ];`,
  "stream: clone() gives two bodies": `
    const response = await fetch(stream("a", ["left", "right"]));
    const copy = response.clone();
    const both = Promise.all([response.text(), copy.arrayBuffer().then((buffer) => buffer.byteLength)]);
    await release("a");
    const used = await fetch(api(A, {}));
    await used.text();
    let error = null;
    try { used.clone(); } catch (thrown) { error = thrown.name; }
    return [await both, error];`,
  "stream: cancel() ends the reading": `
    const response = await fetch(stream("a", ["first", "never"]));
    const reader = response.body.getReader();
    await reader.read();
    const cancelled = await reader.cancel("enough");
    const after = await reader.read();
    const other = await fetch(api(A, {}));
    return [cancelled === undefined, after, await other.body.cancel() === undefined, other.bodyUsed, await other.text().then(() => "read", (error) => error.name)];`,
  "stream: abort breaks the body off": `
    const controller = new AbortController();
    const response = await fetch(stream("a", ["first", "never"]), { signal: controller.signal });
    const reader = response.body.getReader();
    const first = new TextDecoder().decode((await reader.read()).value);
    const pending = reader.read().then(() => "read", (error) => error.name);
    controller.abort();
    const second = await fetch(stream("b", ["first", "never"]), { signal: controller.signal }).then(() => "fetched", (error) => error.name);
    return [first, await pending, await reader.read().then(() => "read", (error) => error.name), await reader.closed.then(() => "closed", (error) => error.name), second];`,
  "stream: for await over a body": `
    const response = await fetch(api(A, { bytes: "616263", type: "text/plain" }));
    const decoder = new TextDecoder();
    let text = "";
    for await (const chunk of response.body) text += decoder.decode(chunk, { stream: true });
    return [text, response.body.locked, response.bodyUsed];`,
  "stream: a Response made of a stream, and the stream of a Blob": `
    const encoder = new TextEncoder();
    const made = (chunks) => new ReadableStream({ start(controller) { for (const chunk of chunks) controller.enqueue(chunk); controller.close(); } });
    const attempt = (run) => { try { return run(); } catch (error) { return error.name; } };
    const response = new Response(made([encoder.encode("str"), encoder.encode("eam")]));
    const locked = made([]);
    locked.getReader();
    const chunks = [];
    for await (const chunk of new Blob(["blob ", "content"]).stream()) chunks.push(Array.from(chunk).length);
    return [
      response.headers.get("content-type"),
      await response.text(),
      await new Response(made(["not bytes"])).text().then(() => "read", (error) => error.name),
      attempt(() => new Response(locked)),
      attempt(() => new Request(api(A, {}), { method: "POST", body: made([]) })),
      new Request(api(A, {}), { method: "POST", body: made([]), duplex: "half" }).body instanceof ReadableStream,
      chunks,
    ];`,
  "ReadableStream: the queue, the controller and the reader": `
    const log = [];
    let controller;
    const stream = new ReadableStream({
      start(given) { controller = given; log.push("start " + given.desiredSize); given.enqueue("a"); log.push("queued " + given.desiredSize); },
      pull(given) { log.push("pull " + given.desiredSize); },
      cancel(reason) { log.push("cancel " + reason); },
    }, { highWaterMark: 2 });
    const reader = stream.getReader();
    const attempt = (run) => { try { return run(); } catch (error) { return error.name; } };
    const results = [stream.locked, attempt(() => stream.getReader()), await reader.read()];
    const waiting = reader.read();
    controller.enqueue("b");
    results.push(await waiting);
    controller.enqueue("c");
    controller.close();
    results.push(attempt(() => controller.enqueue("d")), controller.desiredSize, await reader.read(), await reader.read(), await reader.closed);
    reader.releaseLock();
    results.push(stream.locked, await reader.read().then(() => "read", (error) => error.name));

    const failing = new ReadableStream({ start(given) { given.enqueue(1); given.error(new RangeError("broken")); } });
    const failed = failing.getReader();
    results.push(await failed.read().then(() => "read", (error) => error.name), await failed.closed.then(() => "closed", (error) => error.name));

    const cancelled = new ReadableStream({ cancel(reason) { log.push("cancel " + reason); return "ignored"; } });
    results.push(await cancelled.cancel("why"), await cancelled.getReader().read());
    const busy = new ReadableStream();
    busy.getReader();
    results.push(await busy.cancel().then(() => "cancelled", (error) => error.name), String(busy), typeof ReadableStreamDefaultReader);
    return [results, log];`,
  "ReadableStream: pull is asked for more as it is read": `
    let count = 0;
    const stream = new ReadableStream({ pull(controller) { count++; if (count > 3) controller.close(); else controller.enqueue(count); } }, { highWaterMark: 0 });
    const before = count;
    const read = [];
    for await (const value of stream) read.push(value);
    return [before, read, count];`,
  "ReadableStream: tee()": `
    const source = new ReadableStream({ start(controller) { controller.enqueue("x"); controller.enqueue("y"); controller.close(); } });
    const [left, right] = source.tee();
    const all = async (stream) => { const values = []; for await (const value of stream) values.push(value); return values; };
    return [source.locked, await all(left), await all(right)];`,

  // ---- XMLHttpRequest ----
  "XMLHttpRequest: GET": `return xhr("GET", api(A, { xheader: "seen" }));`,
  "XMLHttpRequest: POST with headers and a body": `
    return xhr("POST", api(A, {}), { headers: { "Content-Type": "application/json", "X-A": "1", "x-a": "2" }, body: JSON.stringify({ a: 1 }) });`,
  "XMLHttpRequest: bodies of other kinds": `
    const form = new FormData();
    form.append("a", "1");
    return [
      await xhr("POST", api(A, {}), { body: new URLSearchParams({ q: "a b" }) }),
      await xhr("POST", api(A, {}), { body: new Uint8Array([104, 105]) }),
      await xhr("POST", api(A, {}), { body: new Blob(["blob"], { type: "text/x-blob" }) }),
      await xhr("POST", api(A, {}), { body: form }),
      await xhr("GET", api(A, {}), { body: "ignored" }),
    ];`,
  "XMLHttpRequest: responseType": `
    const url = api(A, { bytes: "7b2261223a317d", type: "application/json" });
    return [
      await xhr("GET", url, { responseType: "json" }),
      await xhr("GET", url, { responseType: "arraybuffer" }),
      await xhr("GET", url, { responseType: "blob" }),
      await xhr("GET", url, { responseType: "text" }),
      await xhr("GET", api(A, { bytes: "6e6f74206a736f6e" }), { responseType: "json" }),
      await xhr("GET", url, { responseType: "nonsense" }),
    ];`,
  "XMLHttpRequest: statuses": `
    return [await xhr("GET", api(A, { status: 404 })), await xhr("GET", api(A, { status: 204 })), await xhr("HEAD", api(A, {})), await xhr("PUT", api(A, { status: 500 }), { body: "x" })];`,
  "XMLHttpRequest: another origin": `
    return [
      await xhr("GET", api(B, { acao: "*", xheader: "hidden" })),
      await xhr("GET", api(B, { acao: "*", xheader: "shown", aceh: "X-Custom" })),
      await xhr("GET", api(B, {})),
      await xhr("PUT", api(B, { acao: "*", acam: "PUT" }), { body: "x" }),
      await xhr("GET", api(B, { acao: A, acac: "true" }), { withCredentials: true }),
      await xhr("GET", api(B, { acao: "*" }), { withCredentials: true }),
    ];`,
  "XMLHttpRequest: redirects": `
    return [
      await xhr("GET", redirect(A, api(A, {}))),
      await xhr("POST", redirect(A, api(A, {}), { rstatus: 303 }), { body: "x" }),
      await xhr("GET", redirect(A, api(B, {}))),
    ];`,
  "XMLHttpRequest: abort()": `
    const before = await xhr("GET", api(A, { ms: 200 }), { sent: (request) => request.abort() });
    const reading = await xhr("GET", stream("a", ["first", "never"]), {
      opened: (request) => request.addEventListener("progress", () => request.abort(), { once: true }),
    });
    const idle = new XMLHttpRequest();
    idle.abort();
    idle.open("GET", api(A, {}));
    idle.abort();
    return [before, reading, idle.readyState];`,
  "XMLHttpRequest: timeout": `
    return [await xhr("GET", api(A, { ms: 400 }), { timeout: 50 }), await xhr("GET", api(A, {}), { timeout: 5000 })];`,
  "XMLHttpRequest: the response arrives in parts": `
    const seen = [];
    const result = await xhr("GET", stream("a", ["first ", "second"]), {
      opened: (request) => request.addEventListener("progress", () => {
        if (seen.length === 0) { seen.push([request.readyState, request.responseText, request.status]); release("a"); }
      }),
    });
    return [seen, result];`,
  "XMLHttpRequest: upload events": `
    return xhr("POST", api(A, {}), { body: "twelve bytes", upload: true });`,
  "XMLHttpRequest: what may be done when": `
    const attempt = (run) => { try { run(); return "done"; } catch (error) { return error.name; } };
    const request = new XMLHttpRequest();
    const fresh = [request.readyState, request.status, request.statusText, request.responseText, request.response, request.responseType, request.responseURL, request.timeout, request.withCredentials, request.getAllResponseHeaders(), request.getResponseHeader("content-type")];
    const early = [attempt(() => request.send()), attempt(() => request.setRequestHeader("a", "b"))];
    const opening = [attempt(() => request.open("GET", "http://[")), attempt(() => request.open("NOT VALID", "/")), attempt(() => request.open("TRACE", "/")), attempt(() => request.open("get", api(A, {})))];
    const headers = [attempt(() => request.setRequestHeader("bad name", "x")), attempt(() => request.setRequestHeader("x", "bad\\nvalue")), attempt(() => request.setRequestHeader("X-Ok", "1"))];
    request.responseType = "arraybuffer";
    const typed = [attempt(() => request.responseText), request.response];
    const done = new Promise((resolve) => (request.onloadend = resolve));
    request.send();
    const sent = [attempt(() => request.send()), attempt(() => request.setRequestHeader("a", "b")), attempt(() => (request.withCredentials = true))];
    await done;
    const after = [attempt(() => (request.responseType = "text")), attempt(() => request.overrideMimeType("text/plain")), request.response.byteLength > 0, typeof request.onload, request.onloadend === null];
    request.open("GET", api(A, {}));
    const reopened = [request.readyState, request.status, request.response];
    return [fresh, early, opening, headers, typed, sent, after, reopened, [XMLHttpRequest.DONE, request.LOADING, request.upload instanceof XMLHttpRequestUpload, request instanceof EventTarget]];`,
  "XMLHttpRequest: handlers and ProgressEvent": `
    const request = new XMLHttpRequest();
    const log = [];
    request.onreadystatechange = function () { if (this === request && this.readyState === 4) log.push("handler"); };
    request.addEventListener("readystatechange", () => request.readyState === 4 && log.push("listener"));
    const loaded = new Promise((resolve) => (request.onload = (event) => resolve([event.type, event instanceof ProgressEvent, event.target === request, event.bubbles, event.cancelable])));
    request.open("GET", api(A, {}));
    request.send();
    const event = new ProgressEvent("progress", { loaded: 3, total: 10, lengthComputable: true });
    return [await loaded, log, [event.loaded, event.total, event.lengthComputable, new ProgressEvent("x").lengthComputable]];`,
  "writable streams serialize writes and release the lock": `
    const log = [];
    const sink = new WritableStream({
      start() { log.push("start"); },
      async write(value) { log.push(value); await Promise.resolve(); log.push("done"); },
      close() { log.push("close"); },
    });
    const writer = sink.getWriter();
    log.push(sink.locked, writer.desiredSize);
    const one = writer.write(1);
    const two = writer.write(2);
    log.push(writer.desiredSize);
    await Promise.all([one, two, writer.ready]);
    await writer.close();
    await writer.closed;
    log.push(writer.desiredSize);
    writer.releaseLock();
    log.push(sink.locked);
    return log;`,
  "pipeThrough transforms and flushes into pipeTo": `
    const out = [];
    const source = new ReadableStream({ start(c) { c.enqueue(2); c.enqueue(3); c.close(); } });
    const transform = new TransformStream({
      transform(value, c) { c.enqueue(value * 2); },
      flush(c) { c.enqueue("end"); },
    });
    const sink = new WritableStream({ write(v) { out.push(v); }, close() { out.push("closed"); } });
    await source.pipeThrough(transform).pipeTo(sink);
    return [out, source.locked, sink.locked];`,
  "pipeTo propagates failures in both directions": `
    const out = [];
    const bad = new ReadableStream({ start(c) { c.error("source"); } });
    await bad.pipeTo(new WritableStream({abort(e) { out.push(e); }})).catch(e => out.push(e));
    const input = new ReadableStream({start(c) { c.enqueue(1); }, cancel(e) { out.push(e); }});
    await input.pipeTo(new WritableStream({write() { throw "sink"; }})).catch(e => out.push(e));
    const dest = new WritableStream({close() { out.push("closed"); }});
    await new Response("ok").body.pipeTo(dest, {preventClose:true});
    out.push(dest.locked);
    await dest.close();
    return out;`,
  "text streams handle split characters and fetch bodies": `
    const parts = new ReadableStream({start(c) { c.enqueue("a\\ud83d"); c.enqueue("\\ude00"); c.close(); }});
    const text = await new Response(parts.pipeThrough(new TextEncoderStream())).text();
    const bytes = new ReadableStream({start(c) { c.enqueue(new Uint8Array([0xe3])); c.enqueue(new Uint8Array([0x81,0x82])); c.close(); }});
    const values = [];
    for await (const value of bytes.pipeThrough(new TextDecoderStream())) values.push(value);
    const response = await fetch(stream("text", ["hello"]));
    for await (const value of response.body.pipeThrough(new TextDecoderStream())) values.push(value);
    return [text, values];`,
  "EventSource reconnects with the last event ID and dispatches named events": `
    return new Promise(resolve => {
      const log = [];
      const source = new EventSource("/events");
      log.push(source.readyState, source.withCredentials);
      source.onopen = () => log.push("open", source.readyState);
      source.onerror = () => log.push("error", source.readyState);
      source.onmessage = e => log.push(e.data, e.lastEventId, e.origin === A);
      source.addEventListener("resume", e => {
        source.close();
        resolve([...log, e.type, e.data, e.lastEventId, source.readyState]);
      });
    });`,
  "EventSource stops on HTTP 204": `
    return new Promise(resolve => {
      const source = new EventSource("/stop");
      source.onerror = () => { const state = source.readyState; source.close(); resolve(state); };
    });`,
  "EventSource delivers a message before EOF and joins lines split at CRLF": `
    return new Promise(resolve => {
      const messages = [];
      const source = new EventSource(stream("sse", ["data: first\\r\\n\\r\\nda", "ta: second\\r", "\\ndata: line\\r\\n\\r\\n"]));
      source.onmessage = async event => {
        messages.push(event.data);
        if (messages.length === 1) { await release("sse"); await release("sse"); }
        else { source.close(); resolve(messages); }
      };
    });`,
  "pipeTo aborts pending reads and unlocks both streams": `
    const out = [];
    const source = new ReadableStream({cancel(reason) { out.push("source " + reason); }});
    const sink = new WritableStream({abort(reason) { out.push("sink " + reason); }});
    const controller = new AbortController();
    const done = source.pipeTo(sink, {signal: controller.signal});
    await Promise.resolve();
    controller.abort("stop");
    try { await done; } catch (error) { out.push(error); }
    return [out.sort(), source.locked, sink.locked];`,
  "a failed transform rejects the writable and readable sides": `
    const source = new ReadableStream({start(c) { c.enqueue(1); c.close(); }});
    const transform = new TransformStream({transform() { throw "transform"; }});
    const failed = source.pipeTo(transform.writable).catch(e => e);
    const read = transform.readable.getReader().read().catch(e => e);
    return Promise.all([failed, read]);`,
};
