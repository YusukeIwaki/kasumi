// Runs the URL cases against a browser over BiDi and reports what it did.
// Used by the test (against kasumi) and by tools/url-capture.ts (against Chromium).

import { BASE, NAVIGATE, REFERENCES, SCRIPT } from "../bidi/url.cases";
import { type RawServer, serveRaw } from "./raw_server";

export interface NavigateOutcome {
  input: string;
  /** The request target the server received. Absent if nothing was requested. */
  target?: string;
  /** The URL of the context afterwards, as browsingContext.getTree reports it. */
  url?: string;
  /** The BiDi error code, if the command failed. */
  error?: string;
}

export interface ReferenceOutcome {
  reference: string;
  /** The request target of the script. */
  target?: string;
}

export interface ScriptOutcome {
  expression: string;
  /** The value as JSON, or "throws " and the name of the error. */
  result: string;
}

export interface UrlExpectations {
  chromium: string;
  navigate: NavigateOutcome[];
  references: ReferenceOutcome[];
  script: ScriptOutcome[];
}

/** What the expressions in SCRIPT can use. */
const HELPERS = `
  const parts = (u) => [u.href, u.origin, u.protocol, u.username, u.password, u.host, u.hostname, u.port, u.pathname, u.search, u.hash];
  const set = (href, name, value) => { const u = new URL(href); u[name] = value; return parts(u); };
  const link = (tag, href) => { const e = document.createElement(tag); if (href !== undefined) e.setAttribute("href", href); return e; };
  const linkParts = (e) => [...parts(e), e.getAttribute("href")];
  const setLink = (href, name, value, tag = "a") => { const e = link(tag, href); e[name] = value; return linkParts(e); };
`;

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;

const escapeAttribute = (value: string) => value.replaceAll("&", "&amp;").replaceAll('"', "&quot;");

export class UrlProbe {
  private reference = "";
  private server: RawServer;

  /** `send` rejects with an error that has the BiDi error code in `code`. */
  constructor(private send: Send) {
    this.server = serveRaw((target) => {
      if (target === BASE.split("#")[0]) {
        const src = escapeAttribute(this.reference);
        return {
          contentType: "text/html; charset=utf-8",
          body: `<!doctype html><title>base</title><script src="${src}"></script><p>base</p>`,
        };
      }
      // Everything else that document asks for is its script.
      if (this.reference !== "") return { contentType: "text/javascript", body: "" };
      return { contentType: "text/html; charset=utf-8", body: "<!doctype html><title>t</title>" };
    });
  }

  stop(): void {
    this.server.stop();
  }

  /** The placeholders stand for a server whose port differs from run to run. */
  private expand = (text: string) =>
    text.replaceAll("{origin}", this.server.origin).replaceAll("{port}", String(this.server.port));
  private collapse = (text: string) =>
    text
      .replaceAll(this.server.origin, "{origin}")
      .replaceAll(String(this.server.port), "{port}");

  /** Chromium asks for a favicon on its own. */
  private takeTargets(): string[] {
    const targets = this.server.targets.filter((target) => target !== "/favicon.ico");
    this.server.targets.length = 0;
    return targets.map(this.collapse);
  }

  async run(): Promise<Omit<UrlExpectations, "chromium">> {
    const { context } = await this.send("browsingContext.create", { type: "tab" });
    const currentUrl = async () => {
      const { contexts } = await this.send("browsingContext.getTree", {});
      return contexts.find((entry: any) => entry.context === context).url as string;
    };
    const navigate = (url: string) =>
      this.send("browsingContext.navigate", { context, url, wait: "complete" });

    const navigateOutcomes: NavigateOutcome[] = [];
    for (const input of NAVIGATE) {
      // Start each case from the same place, so that a failure leaves a known URL.
      await navigate("about:blank");
      this.takeTargets();
      const outcome: NavigateOutcome = { input };
      try {
        await navigate(this.expand(input));
        outcome.url = this.collapse(await currentUrl());
      } catch (error: any) {
        outcome.error = error.code;
      }
      const [target] = this.takeTargets();
      if (target !== undefined) outcome.target = target;
      navigateOutcomes.push(outcome);
    }

    const referenceOutcomes: ReferenceOutcome[] = [];
    for (const reference of REFERENCES) {
      this.reference = this.expand(reference);
      await navigate("about:blank");
      this.takeTargets();
      await navigate(this.server.origin + BASE);
      const [, target] = this.takeTargets();
      referenceOutcomes.push(target === undefined ? { reference } : { reference, target });
    }
    // The URL class, in a document whose address the cases can count on.
    this.reference = "";
    await navigate(this.server.origin + BASE);
    this.takeTargets();
    const scriptOutcomes: ScriptOutcome[] = [];
    for (const expression of SCRIPT) {
      const wrapped = `(() => { ${HELPERS} try { return JSON.stringify(${expression}) ?? "undefined"; } catch (error) { return "throws " + error.name; } })()`;
      const { result } = await this.send("script.evaluate", {
        expression: wrapped,
        target: { context },
        awaitPromise: false,
      });
      scriptOutcomes.push({ expression, result: this.collapse(String(result?.value)) });
    }
    return { navigate: navigateOutcomes, references: referenceOutcomes, script: scriptOutcomes };
  }
}
