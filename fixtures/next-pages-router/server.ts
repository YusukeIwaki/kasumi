// Stands in for the Next.js server: answers with what `next start` answered
// when the fixture was built (capture.ts). Everything under /_next/static
// is a plain file in site/.

import { join } from "node:path";
import manifest from "./site/captured/manifest.json";

const captured: Record<string, { file: string; type: string }> = manifest;

/** The same URL however its query was written ("+" or "%20", any order). */
const normalize = (url: URL) => {
  const query = new URLSearchParams([...url.searchParams].sort(([a], [b]) => a.localeCompare(b)));
  return url.pathname + (query.size > 0 ? `?${query}` : "");
};
const known = new Map(
  Object.entries(captured).map(([url, entry]) => [
    normalize(new URL(url, "http://fixture")),
    entry,
  ]),
);

export default (request: Request): Response | undefined => {
  const url = new URL(request.url);
  if (url.pathname === "/favicon.ico") return new Response(null, { status: 404 });
  const entry = known.get(normalize(url));
  if (!entry) return undefined;
  return new Response(Bun.file(join(import.meta.dir, "site", entry.file)), {
    headers: { "Content-Type": entry.type },
  });
};
