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
// Not covered, because kasumi does not support them yet: cookies, bodies that
// are not text.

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
};
