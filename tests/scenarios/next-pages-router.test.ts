// "Search the article site for 'ios mdm' and read two of the articles."
//
// The site is a Next.js (Pages Router) app. The whole visit stays in one
// document: the search and the links are client-side route changes. The
// goldens are of the pages at rest (fixtures/next-pages-router/README.md).
// What the tree should be after each step was checked against Chromium by
// doing the same steps there; where it differs from the golden, the
// difference is spelled out.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { KEYS, click, locateByRole, type, waitFor } from "../support/actions";
import type { AXNode } from "../support/a11y";
import type { Json } from "../support/bidi";
import { expectA11yToMatchGolden } from "../support/golden";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type FixtureServer, serveFixture } from "../support/server";

const FIXTURE = "next-pages-router";

let server: FixtureServer;
let kasumi: Kasumi;
let context: string;
beforeAll(async () => {
  server = await serveFixture(FIXTURE);
  kasumi = await launchWithSession();
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterAll(async () => {
  await kasumi.close();
  await server.stop();
});

const url = async () => {
  const { contexts } = await kasumi.bidi.send("browsingContext.getTree");
  return (contexts[0].url as string).replace(server.origin, "");
};

/** The links of the search results, once there are `count` of them. */
const results = (count: number) =>
  waitFor(async () => {
    const articles = await locateByRole(kasumi.bidi, context, "article");
    if (articles.length !== count) return undefined;
    const links: Json[] = [];
    for (const article of articles) {
      links.push(...(await locateByRole(kasumi.bidi, context, "link", { within: article })));
    }
    return links;
  });

/**
 * Resolves once the route change to the page with this title is over: the
 * router pushes the URL, React commits the page, and only then does the route
 * announcer read the new title out. Waiting for something of the new page is
 * not enough, since the announcement comes a task or more later (and a search
 * result already has a heading with the title of its article).
 */
const announced = (title: string) =>
  waitFor(async () => {
    const { root } = await kasumi.bidi.send("kasumi:accessibility.getTree", { context });
    const announces = (node: AXNode, inAlert = false): boolean =>
      (inAlert && node.name === title) ||
      (node.children ?? []).some((child) => announces(child, inAlert || node.role === "alert"));
    return announces(root as AXNode) || undefined;
  });

/** Resolves once React has hydrated the page: the route announcer is its last addition. */
const hydrated = () => waitFor(async () => (await locateByRole(kasumi.bidi, context, "alert"))[0]);

/** What a client-side route change leaves in the tree that a fresh load does not. */
const afterRouteChange = (title: string) => (golden: string) =>
  golden
    // The header's search box keeps what was typed into it.
    .replace(
      '      searchbox "記事をさがす"\n',
      '      searchbox "記事をさがす" value="ios mdm"\n        StaticText "ios mdm"\n',
    )
    // Next.js announces the new page in its live region.
    .replace(/  alert\n$/, `  alert\n    StaticText "${title}"\n`);

test("the pages of the site hydrate without errors", async () => {
  const { bidi } = kasumi;
  await bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/`,
    wait: "complete",
  });
  await hydrated();
  await expectA11yToMatchGolden(bidi, context, FIXTURE, "home");
  expect(kasumi.stderrLines()).toEqual([]);
});

test("searching from the header lists the matching articles", async () => {
  const { bidi } = kasumi;
  const [box] = await locateByRole(bidi, context, "searchbox", { name: "記事をさがす" });
  await click(bidi, context, box!);
  await type(bidi, context, `ios mdm${KEYS.Enter}`);

  expect(await results(3)).toHaveLength(3);
  await announced("ios mdm の検索結果 | Kiji");
  expect(await url()).toBe("/search?q=ios+mdm");
  // The same route change, seen from outside: no new document.
  expect(bidi.events.filter(({ method }) => method === "browsingContext.load")).toHaveLength(1);
  expect(bidi.events.some(({ method }) => method === "browsingContext.historyUpdated")).toBe(true);

  await expectA11yToMatchGolden(bidi, context, FIXTURE, "search-results", (golden) =>
    // The search box in the header still has the focus.
    afterRouteChange("ios mdm の検索結果 | Kiji")(golden).replace(
      'searchbox "記事をさがす" value="ios mdm"',
      "$& focused",
    ),
  );
});

test("the first result opens its article", async () => {
  const { bidi } = kasumi;
  const [first] = await results(3);
  await click(bidi, context, first!);
  await announced("はじめての iOS MDM: 端末を登録するまで | Kiji");

  expect(await url()).toBe("/hinata/articles/ios-mdm-first-steps");
  await expectA11yToMatchGolden(
    bidi,
    context,
    FIXTURE,
    "article-first-steps",
    afterRouteChange("はじめての iOS MDM: 端末を登録するまで | Kiji"),
  );
});

test("going back shows the results again, and the second one opens too", async () => {
  const { bidi } = kasumi;
  await bidi.send("browsingContext.traverseHistory", { context, delta: -1 });
  const [, second] = await results(3);
  expect(await url()).toBe("/search?q=ios+mdm");

  await click(bidi, context, second!);
  await announced("iOS の MDM で配る構成プロファイルの設計メモ | Kiji");
  expect(await url()).toBe("/sora/articles/ios-mdm-profile-design");
  await expectA11yToMatchGolden(
    bidi,
    context,
    FIXTURE,
    "article-profile-design",
    afterRouteChange("iOS の MDM で配る構成プロファイルの設計メモ | Kiji"),
  );
});

test("the article reacts to a click (it is hydrated, not just HTML)", async () => {
  const { bidi } = kasumi;
  const [like] = await locateByRole(bidi, context, "button", { name: "いいね 34" });
  await click(bidi, context, like!);
  expect(await locateByRole(bidi, context, "button", { name: "いいね 35" })).toHaveLength(1);
  expect(kasumi.stderrLines()).toEqual([]);
});

test("a search URL opened directly fills in its results", async () => {
  const { bidi } = kasumi;
  await bidi.send("browsingContext.navigate", {
    context,
    url: `${server.origin}/search?q=ios+mdm`,
    wait: "complete",
  });
  await results(3);
  await expectA11yToMatchGolden(bidi, context, FIXTURE, "search-results");
});
