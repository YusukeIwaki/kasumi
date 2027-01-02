// Runs the media element cases in a browser over BiDi and reports what each
// gave. Used by the test (against kasumi) and by tools/media-capture.ts
// (against Chromium).

import { CASES } from "../bidi/media.cases";

export interface MediaOutcome {
  expression: string;
  /** The value as JSON, or "throws " and the name of the error. */
  result: string;
}

export interface MediaExpectations {
  chromium: string;
  cases: MediaOutcome[];
}

/** What the expressions can use. */
const HELPERS = `
  const video = () => document.createElement("video");
  const audio = () => document.createElement("audio");
  const from = (html) => { const holder = document.createElement("div"); holder.innerHTML = html; return holder.firstChild; };
  const read = (element, names) => names.map((name) => element[name]);
  const thrown = (run) => { try { run(); return "nothing"; } catch (error) { return error.name; } };
  // JSON has no NaN and no undefined.
  const plain = (key, value) => value === undefined ? "undefined" : typeof value === "number" && !Number.isFinite(value) ? String(value) : value;
`;

type Send = (method: string, params: Record<string, unknown>) => Promise<any>;

export async function runMediaCases(send: Send): Promise<MediaOutcome[]> {
  const outcomes: MediaOutcome[] = [];
  for (const expression of CASES) {
    // A context of its own for each: some of them write to the document.
    const { context } = await send("browsingContext.create", { type: "tab" });
    const answer = await send("script.evaluate", {
      expression: `(() => { ${HELPERS} try { return JSON.stringify(${expression}, plain); } catch (error) { return "throws " + error.name; } })()`,
      target: { context },
      awaitPromise: false,
    });
    outcomes.push({ expression, result: answer.type === "success" ? answer.result.value : "evaluation failed" });
    await send("browsingContext.close", { context });
  }
  return outcomes;
}
