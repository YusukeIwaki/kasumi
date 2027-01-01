// What is done to the forms of fixtures/nav-form in tests/bidi/form.test.ts:
// each script runs in the page and submits one form. What Chromium then
// sends, and where it ends up, is recorded in form.chromium.json by
// `bun tools/form-capture.ts`.

const click = (id: string) => `document.getElementById("${id}").click()`;

export const CASES: Record<string, string> = {
  "GET: the data replaces the query of the action": click("get-submit"),
  "POST: urlencoded, with the button that was used": click("post-submit"),
  "POST: another button of the same form": click("post-other"),
  "controls: which ones are sent, and with what": click("controls-submit"),
  "multipart/form-data": click("multipart-submit"),
  "text/plain": click("plain-submit"),
  "the button's formaction, formmethod and formenctype win": click("overrides-submit"),
  // Chromium takes the Content-Type from the button but, unless it says
  // multipart, encodes the body the way the form itself says.
  "the button's formenctype: multipart": click("override-to-multipart"),
  "the button's formenctype: urlencoded on a text/plain form": click("override-to-urlencoded"),
  "no action: the document's own URL": click("no-action-submit"),
  "303 after a POST: the next request is a GET": click("see-other-submit"),
  "307 after a POST: the form is sent again": click("keep-method-submit"),
  "a cancelled submit event sends nothing": click("cancelled-submit"),
  'method="dialog" sends nothing': click("dialog-submit"),
  "form.submit()": `document.getElementById("scripted").submit()`,
  "form.requestSubmit(button)": `document.getElementById("post").requestSubmit(document.getElementById("post-other"))`,
  "form.submit() is not stopped by a submit listener": `document.getElementById("cancelled").submit()`,
  "required stops submission and fires invalid": `const field = document.querySelector("#get [name=empty]");
    field.required = true; field.oninvalid = () => document.title = "Invalid"; document.getElementById("get-submit").click()`,
  "custom validity stops requestSubmit": `document.querySelector("#get input").setCustomValidity("taken"); document.getElementById("get").requestSubmit()`,
  "novalidate bypasses validation": `const form = document.getElementById("get");
    form.querySelector("[name=empty]").required = true; form.noValidate = true; form.requestSubmit()`,
  "formnovalidate bypasses validation": `document.querySelector("#get [name=empty]").required = true;
    const button = document.getElementById("get-submit"); button.formNoValidate = true; button.click()`,
};
