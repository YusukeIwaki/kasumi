// Submits the forms of fixtures/nav-form in a browser over BiDi and reports
// what the server received and where the browser ended up. Used by the test
// (against kasumi) and by tools/form-capture.ts (against Chromium).

import { received } from "../../fixtures/nav-form/server";
import { CASES } from "../bidi/form.cases";
import { type FixtureServer, serveFixture } from "./server";

export interface FormOutcome {
  name: string;
  /** The title and URL of the document the context shows afterwards. */
  title: string;
  url: string;
  requests: typeof received;
}

export interface FormExpectations {
  chromium: string;
  cases: FormOutcome[];
}

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;

export class FormProbe {
  private constructor(
    private send: Send,
    private server: FixtureServer,
  ) {}

  static async start(send: Send): Promise<FormProbe> {
    return new FormProbe(send, await serveFixture("nav-form"));
  }

  stop(): Promise<void> {
    return this.server.stop();
  }

  /** The port differs from run to run, and so does the boundary of a multipart body. */
  private normalize(outcome: FormOutcome): FormOutcome {
    let text = JSON.stringify(outcome).replaceAll(this.server.origin, "{origin}");
    const boundary = /boundary=([-\w]+)/.exec(text)?.[1];
    if (boundary) text = text.replaceAll(boundary, "{boundary}");
    return JSON.parse(text);
  }

  async run(): Promise<FormOutcome[]> {
    const { context } = await this.send("browsingContext.create", { type: "tab" });
    // While a navigation is under way there may be no document to ask.
    const evaluate = async (expression: string) => {
      try {
        const answer = await this.send("script.evaluate", {
          expression,
          target: { context },
          awaitPromise: false,
        });
        return answer.type === "success" ? answer.result.value : undefined;
      } catch {
        return undefined;
      }
    };
    const outcomes: FormOutcome[] = [];
    for (const [name, script] of Object.entries(CASES)) {
      await this.send("browsingContext.navigate", {
        context,
        url: `${this.server.origin}/`,
        wait: "complete",
      });
      received.length = 0;
      await evaluate(`${script}; 0`);
      // The page that answers a form is titled "Received". A form that sends
      // nothing leaves the document where it is: give it time to do otherwise.
      const deadline = Date.now() + 500;
      let title = "";
      while (Date.now() < deadline) {
        title = (await evaluate("document.readyState === 'complete' ? document.title : ''")) ?? "";
        if (title === "Received") break;
        await Bun.sleep(20);
      }
      const url = ((await evaluate("location.href")) ?? "") as string;
      outcomes.push(this.normalize({ name, title, url, requests: [...received] }));
    }
    return outcomes;
  }
}
