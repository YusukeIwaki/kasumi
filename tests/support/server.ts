// Serves a fixture over HTTP with Bun so that kasumi (or Chromium) can load it.
//
// A fixture is a directory under fixtures/. Files in its site/ directory are
// served statically. If the fixture has a server.ts, its default export handles
// requests first and may return undefined to fall through to static files:
//
//   export default (request: Request, server: Server): Response | undefined | Promise<Response | undefined> => ...

import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, normalize, resolve } from "node:path";

export const FIXTURES = resolve(import.meta.dir, "../../fixtures");

export interface FixtureServer {
  /** e.g. "http://127.0.0.1:41234" (no trailing slash) */
  origin: string;
  port: number;
  stop(): Promise<void>;
}

export interface Certificate {
  /** PEM files. */
  key: string;
  cert: string;
  remove(): void;
}

/**
 * Makes a self-signed certificate for the given names ("DNS:kasumi.test",
 * "IP:127.0.0.1"), valid for a day. Nothing trusts it unless told to.
 */
export function selfSignedCertificate(names: string[]): Certificate {
  const directory = mkdtempSync(join(tmpdir(), "kasumi-tls-"));
  const key = join(directory, "key.pem");
  const cert = join(directory, "cert.pem");
  const made = Bun.spawnSync([
    "openssl",
    "req",
    "-x509",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:prime256v1",
    "-nodes",
    "-days",
    "1",
    "-subj",
    "/CN=kasumi test",
    "-addext",
    `subjectAltName=${names.join(",")}`,
    "-keyout",
    key,
    "-out",
    cert,
  ]);
  if (made.exitCode !== 0) throw new Error(`openssl failed: ${made.stderr}`);
  return { key, cert, remove: () => rmSync(directory, { recursive: true }) };
}

type Handler = (
  request: Request,
  server: Bun.Server<undefined>,
) => Response | undefined | Promise<Response | undefined>;

/** Serves over HTTPS when given a certificate. */
export async function serveFixture(name: string, tls?: Certificate): Promise<FixtureServer> {
  const root = join(FIXTURES, name);
  const site = join(root, "site");
  const handlerPath = join(root, "server.ts");
  const handler: Handler | undefined = existsSync(handlerPath)
    ? (await import(handlerPath)).default
    : undefined;

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    tls: tls && { key: Bun.file(tls.key), cert: Bun.file(tls.cert) },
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
    origin: `${tls ? "https" : "http"}://127.0.0.1:${server.port}`,
    port: server.port!,
    stop: () => server.stop(true),
  };
}
