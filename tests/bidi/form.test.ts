// Form submission, compared with what Chromium does. The expectations are
// recorded by `bun tools/form-capture.ts`.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { type FormExpectations, type FormOutcome, FormProbe } from "../support/form_probe";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { CASES } from "./form.cases";
import chromium from "./form.chromium.json";

const expected = chromium as FormExpectations;

let kasumi: Kasumi;
let probe: FormProbe;
let actual: FormOutcome[];
beforeAll(async () => {
  kasumi = await launchWithSession();
  probe = await FormProbe.start((method, params) => kasumi.bidi.send(method, params));
  actual = await probe.run();
}, 30_000);
afterAll(async () => {
  await probe.stop();
  await kasumi.close();
});

test("the recorded expectations cover every case", () => {
  expect(expected.cases.map((outcome) => outcome.name)).toEqual(Object.keys(CASES));
});

test.each(Object.keys(CASES).map((name, index) => [name, index] as const))("%s", (_, index) => {
  expect(actual[index]).toEqual(expected.cases[index]!);
});

// The same scripts run in Chromium in a fresh about:blank context.
async function checkControls(expression: string) {
  const { context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" });
  try {
    const answer = await kasumi.bidi.send("script.evaluate", { expression, target: { context }, awaitPromise: false });
    expect(answer.type).toBe("success");
    return answer.result.value;
  } finally {
    await kasumi.bidi.send("browsingContext.close", { context });
  }
}

test("reportValidity focuses the first unhandled invalid control", async () => {
  const result = await checkControls(`(() => {
    document.body.innerHTML = '<form id="f"><input id="a" required><input id="b" required></form>';
    const events = [];
    f.addEventListener("invalid", e => {
      events.push([e.target.id,e.bubbles,e.cancelable].join(":"));
      if (e.target === a) e.preventDefault();
    }, true);
    const result = f.reportValidity();
    return [result, document.activeElement.id, ...events].join();
  })()`);
  expect(result).toBe("false,b,a:false:true,b:false:true");
});

test("fieldsets, radio groups, placeholders and controls outside the form", async () => {
  const result = await checkControls(`(() => {
    document.body.innerHTML = '<form id="f"><fieldset disabled><input id="a" required></fieldset><textarea required readonly></textarea><input type="radio" name="q" required><input id="b" type="radio" name="q"><select required id="s"><option value="">Choose</option><option value="ok">Ok</option></select></form><input required form="f" id="c">';
    const result = [a.willValidate, b.validity.valueMissing, s.validity.valueMissing, f.checkValidity()];
    b.checked = true;
    s.value = "ok";
    result.push(f.matches(":invalid"));
    c.value = "done";
    return [...result, f.checkValidity(), f.matches(":valid")].join();
  })()`);
  expect(result).toBe("false,true,true,false,true,true,true");
});

test("validity selectors update the cascade when constraints or values change", async () => {
  const result = await checkControls(`(() => {
    document.body.innerHTML = '<style>input:invalid { display:none }</style><input id="a" required pattern="abc">';
    const visible = () => getComputedStyle(a).display;
    const list = [visible()];
    a.value = "abc"; list.push(visible());
    a.value = "bad"; list.push(visible());
    a.removeAttribute("pattern"); list.push(visible());
    return list.join();
  })()`);
  expect(result).toBe("none,inline-block,none,inline-block");
});
