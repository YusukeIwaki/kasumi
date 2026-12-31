// Reads fixtures/<name>/fixture.json. See docs/golden.md for the format.

import { readdirSync } from "node:fs";
import { join } from "node:path";
import { FIXTURES } from "./server";

/** "pass": must match the golden. "failing": known not to match yet. */
export type Expectation = "pass" | "failing";

export interface FixturePage {
  /** File name stem of the goldens: golden/<name>.a11y.txt, .png and .snapshot.yml */
  name: string;
  /** URL path on the fixture server, e.g. "/" */
  path: string;
  a11y: Expectation;
  image: Expectation;
  /** The snapshot for agents, against what Playwright takes of the page. */
  snapshot: Expectation;
  /** Maximum image difference score. Defaults to DEFAULT_THRESHOLD. */
  imageThreshold?: number;
}

export interface Fixture {
  name: string;
  /** What this fixture exists to exercise, in one sentence. */
  description: string;
  pages: FixturePage[];
}

export async function loadFixture(name: string): Promise<Fixture> {
  const json = await Bun.file(join(FIXTURES, name, "fixture.json")).json();
  return { name, ...json };
}

export function listFixtures(): string[] {
  return readdirSync(FIXTURES, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => entry.name)
    .sort();
}

export function goldenPath(
  fixture: string,
  page: string,
  kind: "a11y.txt" | "png" | "snapshot.yml",
): string {
  return join(FIXTURES, fixture, "golden", `${page}.${kind}`);
}
