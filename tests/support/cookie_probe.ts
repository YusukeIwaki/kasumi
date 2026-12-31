// Takes the steps of tests/bidi/cookie.cases.ts in a browser over BiDi and
// reports what each one led to. Used by the test (against kasumi) and by
// tools/cookie-capture.ts (against Chromium).
//
// The browser has to reach every name of `HOSTS` at 127.0.0.1 (`RULES` says
// how, for kasumi and for Chromium) and accept the server's certificate.

import { received } from "../../fixtures/cookie-session/server";
import { type Origins, type Step, cases } from "../bidi/cookie.cases";
import { type Certificate, type FixtureServer, selfSignedCertificate, serveFixture } from "./server";

const HOSTS = {
  app: "app.example.test",
  api: "api.example.test",
  other: "other.test",
  uk: "kasumi-fixture.co.uk",
  ukWww: "www.kasumi-fixture.co.uk",
  hostingA: "kasumi-fixture-a.github.io",
  hostingB: "kasumi-fixture-b.github.io",
  plain: "plain.example.test",
};
const SUFFIXES = ["test", "co.uk", "github.io"];
export const RULES = {
  /** The value of KASUMI_RESOLVE. */
  kasumi: SUFFIXES.map((suffix) => `*.${suffix}=127.0.0.1`).join(","),
  /** The value of Chromium's --host-resolver-rules. */
  chromium: SUFFIXES.map((suffix) => `MAP *.${suffix} 127.0.0.1`).join(", "),
};

export interface StepOutcome {
  /** What a script returned or a command answered. */
  answer: unknown;
  /** What the server received: "host METHOD target | Cookie | Sec-Fetch-Site -Mode -Dest -User". */
  requests: string[];
  /** `document.cookie` afterwards. */
  cookie: string;
}

export interface CookieOutcome {
  name: string;
  steps: StepOutcome[];
  /** The cookies that exist in the end, as `storage.getCookies` tells. */
  jar: unknown[];
}

export interface CookieExpectations {
  chromium: string;
  cases: CookieOutcome[];
}

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;

/** Available to the scripts of the cases. */
const HELPERS = `
  const get = (url, credentials) =>
    fetch(url, credentials ? { credentials } : {}).then((response) => response.status, () => "failed");
`;

export class CookieProbe {
  private constructor(
    private send: Send,
    private secure: FixtureServer,
    private plain: FixtureServer,
    private certificate: Certificate,
    readonly origins: Origins,
  ) {}

  static async start(send: Send): Promise<CookieProbe> {
    const certificate = selfSignedCertificate(Object.values(HOSTS).map((host) => `DNS:${host}`));
    const secure = await serveFixture("cookie-session", certificate);
    const plain = await serveFixture("cookie-session");
    const https = (host: string) => `https://${host}:${secure.port}`;
    const origins: Origins = {
      app: https(HOSTS.app),
      api: https(HOSTS.api),
      other: https(HOSTS.other),
      uk: https(HOSTS.uk),
      ukWww: https(HOSTS.ukWww),
      hostingA: https(HOSTS.hostingA),
      hostingB: https(HOSTS.hostingB),
      plain: `http://${HOSTS.plain}:${plain.port}`,
      loop: `http://127.0.0.1:${plain.port}`,
      local: `http://localhost:${plain.port}`,
    };
    return new CookieProbe(send, secure, plain, certificate, origins);
  }

  /** The names of the cases, in order. */
  static names(): string[] {
    const placeholders = Object.fromEntries(Object.keys(HOSTS).concat("loop", "local").map((name) => [name, `{${name}}`]));
    return Object.keys(cases(placeholders as unknown as Origins));
  }

  async stop(): Promise<void> {
    await this.secure.stop();
    await this.plain.stop();
    this.certificate.remove();
  }

  /** The ports differ from run to run: origins are written as {app}, {other}, ... */
  private normalize<T>(value: T): T {
    let text = JSON.stringify(value);
    for (const [name, origin] of Object.entries(this.origins)) {
      text = text.replaceAll(origin, `{${name}}`).replaceAll(encodeURIComponent(origin), `{${name}}`);
    }
    // What is left of the ports is in URLs within URLs.
    return JSON.parse(text.replaceAll(String(this.secure.port), "{tls}").replaceAll(String(this.plain.port), "{tcp}"));
  }

  async run(): Promise<CookieOutcome[]> {
    const outcomes: CookieOutcome[] = [];
    for (const [name, steps] of Object.entries(cases(this.origins))) {
      outcomes.push(this.normalize({ name, ...(await this.take(steps)) }));
    }
    return outcomes;
  }

  private async take(steps: Step[]): Promise<{ steps: StepOutcome[]; jar: unknown[] }> {
    await this.send("storage.deleteCookies", {});
    const { context } = await this.send("browsingContext.create", { type: "tab" });
    const evaluate = async (expression: string) => {
      try {
        const answer = await this.send("script.evaluate", { expression, target: { context }, awaitPromise: true });
        return answer.type === "success" ? answer.result.value : `throws`;
      } catch {
        // While a navigation is under way there may be no document to ask.
        return undefined;
      }
    };
    const now = () => Math.floor(Date.now() / 1000);
    // A cookie as storage.getCookies tells it, without what differs from run to run.
    const tidy = (cookie: any) => {
      const life = cookie.expiry === undefined ? undefined : cookie.expiry - now();
      const value = cookie.value?.value ?? "";
      // Chromium adds fields of its own ("goog:...").
      const standard = Object.fromEntries(Object.entries(cookie).filter(([key]) => !key.includes(":")));
      return {
        ...standard,
        value: value.length > 100 ? `${value.length} characters` : value,
        // To the day, or for a short life, to a hundred seconds.
        expiry: life === undefined ? "session" : life > 172800 ? `${Math.round(life / 86400)} days` : `${Math.round(life / 100) * 100} s`,
      };
    };
    const byName = (a: any, b: any) => `${a.name} ${a.domain} ${a.path}`.localeCompare(`${b.name} ${b.domain} ${b.path}`);
    const command = async (method: string, params: Record<string, unknown>) => {
      try {
        const result = await this.send(method, params);
        return "cookies" in result ? { ...result, cookies: result.cookies.map(tidy).sort(byName) } : result;
      } catch (error: any) {
        // Clients word their errors differently; the code is in there somewhere.
        const text = `${error?.code ?? ""} ${error?.message ?? error}`;
        const code = /unable to set cookie|invalid argument|no such frame|no such user context|unsupported operation|unknown error|underspecified storage partition/.exec(text);
        return { error: code?.[0] ?? text };
      }
    };

    const outcomes: StepOutcome[] = [];
    for (const step of steps) {
      received.length = 0;
      let answer: unknown = null;
      if ("go" in step) {
        await command("browsingContext.navigate", { context, url: step.go, wait: "complete" });
      } else if ("run" in step) {
        answer = (await evaluate(`(async () => { ${HELPERS} ${step.run} })()`)) ?? null;
      } else if ("click" in step) {
        const { nodes } = await this.send("browsingContext.locateNodes", { context, locator: { type: "css", value: `#${step.click}` } });
        await this.send("input.performActions", {
          context,
          actions: [
            {
              type: "pointer",
              id: "mouse",
              actions: [
                { type: "pointerMove", x: 0, y: 0, origin: { type: "element", element: { sharedId: nodes[0].sharedId } } },
                { type: "pointerDown", button: 0 },
                { type: "pointerUp", button: 0 },
              ],
            },
          ],
        });
        await this.send("input.releaseActions", { context });
      } else {
        const [method, params] = step.bidi;
        answer = await command(method, params({ context, now: now() }));
      }
      // What a step sets off takes a moment: wait until the document is
      // loaded and the server has heard nothing for a while.
      let cookie: string | undefined;
      let seen = -1;
      let quietSince = Date.now();
      const deadline = Date.now() + 3000;
      while (Date.now() < deadline) {
        await Bun.sleep(20);
        if (received.length !== seen) {
          seen = received.length;
          quietSince = Date.now();
        }
        if (Date.now() - quietSince < 150) continue;
        // A blank document has no cookies to ask for.
        cookie = await evaluate(
          `document.readyState !== "complete" ? undefined : location.protocol.startsWith("http") ? document.cookie : ""`,
        );
        if (cookie !== undefined && received.length === seen) break;
      }
      // In which order a page asks for the things it needs is not what is
      // compared: the requests of a step are sorted.
      const requests = received
        .map((request) => `${request.host} ${request.method} ${request.target} | ${request.cookie} | ${request.fetch}`)
        .sort();
      const long = (text: string) => (text.length > 300 ? `${text.length} characters` : text);
      outcomes.push({ answer, requests: requests.map(long), cookie: long(cookie ?? "") });
    }
    const { cookies } = (await command("storage.getCookies", {})) as { cookies: unknown[] };
    await this.send("browsingContext.close", { context });
    return { steps: outcomes, jar: cookies };
  }
}
