// Serves a fixture over HTTP with Bun so that kasumi (or Chromium) can load it.
//
// A fixture is a directory under fixtures/. Files in its site/ directory are
// served statically. If the fixture has a server.ts, its default export handles
// requests first and may return undefined to fall through to static files:
//
//   export default (request: Request, server: Server): Response | undefined | Promise<Response | undefined> => ...

import { existsSync } from "node:fs";
import { join, normalize, resolve } from "node:path";

export const FIXTURES = resolve(import.meta.dir, "../../fixtures");

export interface FixtureServer {
  /** e.g. "http://127.0.0.1:41234" (no trailing slash) */
  origin: string;
  stop(): Promise<void>;
}

type Handler = (
  request: Request,
  server: Bun.Server<undefined>,
) => Response | undefined | Promise<Response | undefined>;

export async function serveFixture(name: string): Promise<FixtureServer> {
  const root = join(FIXTURES, name);
  const site = join(root, "site");
  const handlerPath = join(root, "server.ts");
  const handler: Handler | undefined = existsSync(handlerPath)
    ? (await import(handlerPath)).default
    : undefined;

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request, server) {
      const handled = await handler?.(request, server);
      if (handled) return handled;

      let path = normalize(decodeURIComponent(new URL(request.url).pathname));
      if (path.endsWith("/")) path += "index.html";
      const file = Bun.file(join(site, path));
      if (!join(site, path).startsWith(site) || !(await file.exists())) {
        return new Response("Not Found", { status: 404 });
      }
      return new Response(file);
    },
  });
  return {
    origin: `http://127.0.0.1:${server.port}`,
    stop: () => server.stop(true),
  };
}
