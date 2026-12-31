// Runs the fetch cases against a browser over BiDi and reports what its
// scripts saw and what the servers received. Used by the test (against
// kasumi) and by tools/fetch-capture.ts (against Chromium).

import { CASES } from "../bidi/fetch.cases";

/** The request headers worth comparing: the ones the Fetch Standard decides. */
const COMPARED = [
  "accept",
  "access-control-request-headers",
  "access-control-request-method",
  "authorization",
  "content-length",
  "content-type",
  "origin",
  "referer",
  "sec-fetch-dest",
  "sec-fetch-mode",
  "sec-fetch-site",
  "x-a",
  "x-b",
  "x-custom",
];

export interface SeenRequest {
  /** Which origin received it: "A" or "B". */
  server: string;
  method: string;
  target: string;
  headers: Record<string, string>;
  body: string;
}

export interface FetchOutcome {
  name: string;
  /** What the case's script returned. */
  result: unknown;
  requests: SeenRequest[];
}

export interface FetchExpectations {
  chromium: string;
  cases: FetchOutcome[];
}

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;

/** Runs inside the page, around every case. */
const HELPERS = `
  const api = (origin, options) => origin + "/api?" + new URLSearchParams({ case: CASE, ...options });
  const redirect = (origin, to, options = {}) => origin + "/redirect?" + new URLSearchParams({ case: CASE, to, ...options });
  const outcome = async (promise) => {
    try {
      const response = await promise;
      return {
        type: response.type,
        status: response.status,
        ok: response.ok,
        statusText: response.statusText,
        url: response.url,
        redirected: response.redirected,
        // Without the headers that the server software adds as it sees fit.
        headers: [...response.headers].filter(
          ([name]) => !["connection", "content-length", "date", "keep-alive"].includes(name),
        ),
        body: await response.text(),
      };
    } catch (error) {
      return { error: error.name + ": " + error.message };
    }
  };
`;

export class FetchProbe {
  private seen: SeenRequest[] = [];
  private servers: Bun.Server<undefined>[];

  constructor(private send: Send) {
    this.servers = ["A", "B"].map((name) =>
      Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (request) => this.answer(name, request) }),
    );
  }

  private get origins(): string[] {
    return this.servers.map((server) => `http://127.0.0.1:${server.port}`);
  }

  stop(): void {
    for (const server of this.servers) server.stop(true);
  }

  /** The ports differ from run to run: the origins are written as {A} and {B}. */
  private collapse<T>(value: T): T {
    const [a, b] = this.origins as [string, string];
    const text = JSON.stringify(value ?? null)
      .replaceAll(a, "{A}")
      .replaceAll(b, "{B}")
      // An origin inside a query string is percent-encoded, perhaps several
      // times over: only its port still reads the same.
      .replaceAll(new URL(a).port, "{A's port}")
      .replaceAll(new URL(b).port, "{B's port}")
      // The boundary of a multipart body is random.
      .replaceAll(/----WebKitFormBoundary[A-Za-z0-9]{16}/g, "{boundary}");
    return JSON.parse(text);
  }

  /**
   * /api answers as its query says:
   *   status, pstatus   the status of the response, and of the answer to a preflight
   *   acao, pacao       Access-Control-Allow-Origin of the response; of the preflight
   *                     (the same unless given; "none" leaves it out)
   *   acam, acah, acac  Access-Control-Allow-Methods, -Headers, -Credentials (preflight;
   *                     acac on both)
   *   aceh, maxage      Access-Control-Expose-Headers, Access-Control-Max-Age
   *   xheader           the value of an X-Custom response header
   *   ms                answer after that many milliseconds
   *   bytes             the body of the response, in hex, instead of the usual JSON
   *   echo              the body of the response is that of the request
   *   type              the Content-Type of the response
   *
   * /redirect answers with a redirect to `to` ("itself": to the same URL)
   * with the status `rstatus` (302 unless given), and otherwise takes the
   * same options.
   */
  private async answer(server: string, request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname === "/page") {
      return new Response("<!doctype html><title>page</title>", {
        headers: { "Content-Type": "text/html; charset=utf-8" },
      });
    }
    if (url.pathname !== "/api" && url.pathname !== "/redirect") {
      return new Response("", { status: 404 });
    }
    // A body that is not text is noted in hex.
    const sent = new Uint8Array(await request.arrayBuffer());
    let body: string;
    try {
      body = new TextDecoder("utf-8", { fatal: true }).decode(sent);
    } catch {
      body = `hex:${sent.toHex()}`;
    }
    const headers: Record<string, string> = {};
    for (const name of COMPARED) {
      const value = request.headers.get(name);
      if (value !== null) headers[name] = value;
    }
    this.seen.push({ server, method: request.method, target: url.pathname + url.search, headers, body });

    const option = (name: string) => url.searchParams.get(name);
    const out = new Headers({ "Content-Type": "application/json" });
    const set = (header: string, value: string | null) => {
      if (value !== null && value !== "none") out.set(header, value);
    };
    await Bun.sleep(Number(option("ms") ?? 0));
    set("Access-Control-Allow-Credentials", option("acac"));
    if (request.method === "OPTIONS") {
      set("Access-Control-Allow-Origin", option("pacao") ?? option("acao"));
      set("Access-Control-Allow-Methods", option("acam"));
      set("Access-Control-Allow-Headers", option("acah"));
      set("Access-Control-Max-Age", option("maxage"));
      return new Response(null, { status: Number(option("pstatus") ?? 204), headers: out });
    }
    set("Access-Control-Allow-Origin", option("acao"));
    if (url.pathname === "/redirect") {
      // "itself": a redirect that never ends.
      out.set("Location", option("to") === "itself" ? url.href : (option("to") ?? ""));
      return new Response(null, { status: Number(option("rstatus") ?? 302), headers: out });
    }
    set("Access-Control-Expose-Headers", option("aceh"));
    set("X-Custom", option("xheader"));
    const status = Number(option("status") ?? 200);
    set("Content-Type", option("type"));
    if (option("bytes") !== null) return new Response(Uint8Array.fromHex(option("bytes")!), { status, headers: out });
    if (option("echo") !== null) return new Response(sent, { status, headers: out });
    const text = JSON.stringify({ method: request.method, body });
    return new Response([204, 304].includes(status) || request.method === "HEAD" ? null : text, {
      status,
      headers: out,
    });
  }

  async run(): Promise<FetchOutcome[]> {
    const [a, b] = this.origins;
    const { context } = await this.send("browsingContext.create", { type: "tab" });
    await this.send("browsingContext.navigate", { context, url: `${a}/page`, wait: "complete" });

    const outcomes: FetchOutcome[] = [];
    for (const [name, script] of Object.entries(CASES)) {
      this.seen.length = 0;
      // The script's result comes back as JSON, which reads the same from every browser.
      const answer = await this.send("script.callFunction", {
        functionDeclaration: `async (A, B, CASE) => {
          ${HELPERS}
          return JSON.stringify((await (async () => { ${script} })()) ?? null);
        }`,
        arguments: [a, b, name].map((value) => ({ type: "string", value })),
        target: { context },
        awaitPromise: true,
      });
      const result =
        answer.type === "success"
          ? JSON.parse(answer.result.value)
          : { threw: answer.exceptionDetails.text };
      outcomes.push(this.collapse({ name, result, requests: [...this.seen] }));
    }
    return outcomes;
  }
}
