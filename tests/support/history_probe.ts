// Takes the steps of tests/bidi/history.cases.ts in a browser over BiDi and
// reports what each one led to. Used by the test (against kasumi) and by
// tools/history-capture.ts (against Chromium).

import { CASES, type Step } from "../bidi/history.cases";
import { type FixtureServer, serveFixture } from "./server";

export interface StepOutcome {
  /** What the command answered: a result, an error code, or what a script threw. */
  answer: unknown;
  /** Where the context is afterwards. */
  url: string;
  title: string;
  /** `history.length` and `history.state`. */
  length: number;
  state: unknown;
  /** What fixtures/nav-history/site/log.js noted in the document. */
  log: string[];
  /** The browsingContext events, as "name url navigation". */
  events: string[];
}

export interface HistoryOutcome {
  name: string;
  steps: StepOutcome[];
}

export interface HistoryExpectations {
  chromium: string;
  cases: HistoryOutcome[];
}

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;
interface BidiEvent {
  method: string;
  params: any;
}

const SNAPSHOT = `document.readyState !== "complete" ? null : JSON.stringify({
  url: location.href, title: document.title, length: history.length, state: history.state ?? null,
  log: window.log ? log.splice(0) : [],
})`;

export class HistoryProbe {
  private events: BidiEvent[] = [];

  private constructor(
    private send: Send,
    private server: FixtureServer,
  ) {}

  /** `listen` is given what to call with every event the browser sends. */
  static async start(send: Send, listen: (listener: (event: BidiEvent) => void) => void): Promise<HistoryProbe> {
    const probe = new HistoryProbe(send, await serveFixture("nav-history"));
    listen((event) => {
      // Contexts coming and going are not what is looked at here.
      if (/^browsingContext\.(?!context)/.test(event.method)) probe.events.push(event);
    });
    await send("session.subscribe", { events: ["browsingContext"] });
    return probe;
  }

  stop(): Promise<void> {
    return this.server.stop();
  }

  async run(): Promise<HistoryOutcome[]> {
    const outcomes: HistoryOutcome[] = [];
    for (const [name, steps] of Object.entries(CASES)) {
      outcomes.push({ name, steps: await this.take(steps) });
    }
    return JSON.parse(JSON.stringify(outcomes).replaceAll(this.server.origin, ""));
  }

  private async take(steps: Step[]): Promise<StepOutcome[]> {
    const { context } = await this.send("browsingContext.create", { type: "tab" });
    // Navigation ids differ from browser to browser: they are numbered in
    // the order they are first seen.
    const navigations = new Map<string, string>();
    const alias = (id: string | null | undefined) => {
      if (id === null || id === undefined) return null;
      if (!navigations.has(id)) navigations.set(id, `n${navigations.size + 1}`);
      return navigations.get(id)!;
    };
    const evaluate = async (expression: string) => {
      try {
        const answer = await this.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
        return answer.type === "success" ? answer.result.value : undefined;
      } catch {
        // While a navigation is under way there may be no document to ask.
        return undefined;
      }
    };
    const command = async (method: string, params: Record<string, unknown>) => {
      try {
        const result = await this.send(method, { context, ...params });
        return "navigation" in result ? { ...result, navigation: alias(result.navigation) } : result;
      } catch (error: any) {
        // Clients word their errors differently; the code is in there somewhere.
        const text = `${error?.code ?? ""} ${error?.message ?? error}`;
        return { error: /no such history entry|invalid argument|no such frame|unknown error/.exec(text)?.[0] ?? text };
      }
    };

    const outcomes: StepOutcome[] = [];
    for (const step of steps) {
      this.events.length = 0;
      let answer: unknown;
      if ("go" in step) {
        answer = await command("browsingContext.navigate", { url: this.server.origin + step.go, wait: "complete" });
      } else if ("run" in step) {
        answer = await evaluate(
          `(() => { try { ${step.run}; return "ok"; } catch (error) { return "throws " + error.name; } })()`,
        );
      } else if ("traverse" in step) {
        answer = await command("browsingContext.traverseHistory", { delta: step.traverse });
      } else {
        answer = await command("browsingContext.reload", step.reload);
      }
      // What a step sets off takes a moment: wait until the document is
      // loaded and nothing has happened for a while.
      let snapshot: string | null = null;
      let seen = -1;
      let quietSince = Date.now();
      const deadline = Date.now() + 3000;
      while (Date.now() < deadline) {
        await Bun.sleep(25);
        if (this.events.length !== seen) {
          seen = this.events.length;
          quietSince = Date.now();
        }
        if (Date.now() - quietSince < 200) continue;
        snapshot = (await evaluate(SNAPSHOT)) ?? null;
        if (snapshot !== null && this.events.length === seen) break;
      }
      const events = this.events
        .filter((event) => event.params?.context === context)
        .map((event) => `${event.method.split(".")[1]} ${event.params.url} ${alias(event.params.navigation)}`);
      outcomes.push({ answer: answer ?? null, ...JSON.parse(snapshot ?? `{"url":"","title":"","length":0,"state":null,"log":[]}`), events });
    }
    await this.send("browsingContext.close", { context });
    return outcomes;
  }
}
