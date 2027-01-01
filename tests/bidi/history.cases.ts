// What is done to fixtures/nav-history in tests/bidi/history.test.ts. Each
// case starts in a new context and takes its steps one after the other; after
// each step the document, the history and the BiDi events are noted. What
// Chromium does is recorded in history.chromium.json by
// `bun tools/history-capture.ts`.

export type Step =
  /** `browsingContext.navigate` to this path, waiting for the load. */
  | { go: string }
  /** Statements that run in the page. */
  | { run: string }
  /** `browsingContext.traverseHistory` by this many entries. */
  | { traverse: number }
  /** `browsingContext.reload`, with these parameters. */
  | { reload: Record<string, unknown> };

const start: Step = { go: "/index.html" };
const click = (id: string): Step => ({ run: `document.getElementById("${id}").click()` });
const run = (script: string): Step => ({ run: script });

export const CASES: Record<string, Step[]> = {
  "pushState adds an entry, back and forward move between them": [
    start,
    run(`history.pushState({ page: 1 }, "", "?page=1")`),
    run(`history.pushState({ page: 2 }, "", "?page=2")`),
    run(`history.back()`),
    run(`history.back()`),
    run(`history.forward()`),
  ],
  "pushState after going back drops the entries ahead": [
    start,
    run(`history.pushState(1, "", "?a")`),
    run(`history.pushState(2, "", "?b")`),
    run(`history.go(-2)`),
    run(`history.pushState(3, "", "?c")`),
    run(`history.forward()`),
  ],
  "replaceState changes the entry in place": [
    start,
    run(`history.replaceState({ replaced: true }, "", "/elsewhere?x#y")`),
    run(`history.pushState(null, "")`),
    run(`history.back()`),
  ],
  "pushState: what it accepts": [
    start,
    run(`history.pushState(null, "", "https://example.com/")`),
    run(`history.pushState(() => {}, "")`),
    run(`history.pushState({ nested: [1, "two", null, { three: true }] }, "", "#in-place")`),
    run(`history.replaceState(undefined, "", "")`),
  ],
  "location.hash: a fragment navigation": [
    start,
    run(`location.hash = "section"`),
    run(`location.hash = "#section"`),
    run(`location.hash = ""`),
    run(`history.go(-1)`),
  ],
  "a link to a fragment": [start, click("to-section"), click("to-section"), run(`history.back()`), run(`history.forward()`)],
  "location.href to a fragment of this document": [
    start,
    run(`location.href = "#section"`),
    run(`location.href = location.pathname + "#other"`),
    run(`location.href = location.href`),
  ],
  "back over pushState and a fragment: popstate, then hashchange": [
    start,
    run(`history.pushState("s", "", "#one")`),
    run(`location.hash = "two"`),
    run(`history.back()`),
    run(`history.back()`),
  ],
  "location.href to another document, and back": [
    start,
    run(`location.href = "other.html?from=href"`),
    run(`history.back()`),
    run(`history.forward()`),
  ],
  "location.assign and location.replace": [
    start,
    run(`location.assign("other.html?assign")`),
    run(`location.replace("index.html?replace")`),
    run(`history.back()`),
  ],
  "location = and document.location =": [
    start,
    run(`location = "other.html?window"`),
    run(`document.location = "index.html?document"`),
  ],
  "the parts of location": [
    start,
    run(`location.search = "?q=1"`),
    run(`location.pathname = "/other.html"`),
    run(`log.push([location.protocol, location.hostname, location.pathname, location.search, location.hash, String(location) === location.href, location.origin === location.protocol + "//" + location.host].join(" "))`),
  ],
  "location.replace to a fragment": [start, run(`location.replace("#replaced")`), run(`location.replace("#again")`)],
  "location.assign with a URL that does not parse": [start, run(`location.assign("http://[")`)],
  "location.reload()": [start, run(`history.pushState({ kept: 1 }, "", "?pushed")`), run(`location.reload()`)],
  "history.go(0) reloads": [start, run(`history.go(0)`)],
  "history.go beyond the ends does nothing": [start, run(`history.go(-3)`), run(`history.go(2)`)],
  "a link to another document, and browsingContext.traverseHistory": [
    start,
    click("to-other"),
    { traverse: -1 },
    { traverse: 1 },
    { traverse: 0 },
  ],
  "traverseHistory beyond the ends": [start, { traverse: -5 }, { traverse: 1 }],
  "traverseHistory to the blank document the context began with": [start, { traverse: -1 }, { traverse: 1 }],
  "traverseHistory within a document": [
    start,
    run(`history.pushState({ n: 1 }, "", "?n=1")`),
    run(`location.hash = "x"`),
    { traverse: -2 },
    { traverse: 2 },
  ],
  "state comes back with its entry in a new document": [
    start,
    run(`history.replaceState({ scroll: 3 }, "")`),
    click("to-other"),
    run(`history.pushState({ other: true }, "", "?pushed")`),
    { traverse: -2 },
    { traverse: 2 },
  ],
  "a link to the document's own URL": [start, click("to-here")],
  "navigate to the URL that is already shown": [start, { go: "/index.html" }, { go: "/index.html#section" }],
  "navigate to a fragment of the document that is shown": [start, { go: "/index.html#section" }, { traverse: -1 }],
  "a form sent with GET, and back": [start, click("search-go"), { traverse: -1 }],
  "leaving while the document loads": [{ go: "/early.html" }],
  "browsingContext.reload": [
    start,
    run(`history.pushState({ kept: 2 }, "", "?reload#here")`),
    { reload: { wait: "complete" } },
    { reload: {} },
    { reload: { ignoreCache: true, wait: "interactive" } },
  ],
  "leaving and showing a document": [
    { go: "/lifecycle.html" }, { go: "/lifecycle.html?next" }, { reload: { wait: "complete" } },
  ],
  "fragment positions and scroll events": [
    { go: "/scroll.html#target" }, run('location.hash = "top"'), click("jump"),
    run("log.push(String(scrollY))"),
  ],
  "scroll positions belong to history entries": [
    { go: "/scroll.html" }, run('scrollTo(0, 180); history.pushState(null, "", "?two"); scrollTo(0, 460)'),
    { traverse: -1 }, run("log.push(String(scrollY))"), { traverse: 1 }, run("log.push(String(scrollY))"),
    run('history.scrollRestoration = "manual"; history.back()'),
    run('log.push(scrollY + " " + history.scrollRestoration)'), { traverse: 1 },
    run('log.push(scrollY + " " + history.scrollRestoration)'),
  ],
  "returning to a different document restores its position": [
    { go: "/scroll.html" }, run("scrollTo(0, 325)"), start, { traverse: -1 }, run("log.push(String(scrollY))"),
  ],
};
