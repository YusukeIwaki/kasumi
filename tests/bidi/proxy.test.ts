// The proxy only ever dials the two loopback fixtures, never the requested host.
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { connect, createServer, type Socket } from "node:net";
import { requests } from "../../fixtures/http-basics/server";
import { launch, type Kasumi } from "../support/kasumi";
import {
  type Certificate,
  type FixtureServer,
  selfSignedCertificate,
  serveFixture,
} from "../support/server";

let plain: FixtureServer;
let secure: FixtureServer;
let cert: Certificate;
let kasumi: Kasumi;
let endpoint: string;
let context: string;
const heads: string[] = [];
const sockets = new Set<Socket>();
const proxy = createServer((client) => {
  sockets.add(client);
  client.on("error", () => client.destroy());
  client.on("close", () => sockets.delete(client));
  let pending = "";
  client.on("data", function head(chunk) {
    pending += chunk.toString();
    if (!pending.includes("\r\n\r\n")) return;
    client.off("data", head);
    client.pause();
    heads.push(pending);
    const tunnel = pending.startsWith("CONNECT ");
    if (pending.startsWith("CONNECT denied.test:")) {
      client.end("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
      return;
    }
    const upstream = connect(tunnel ? secure.port : plain.port, "127.0.0.1", () => {
      if (tunnel) {
        client.write("HTTP/1.1 200 Connection Established\r\n");
        setTimeout(() => client.write("\r\n"), 5);
      } else {
        // Forward a single absolute-form request in origin-form.
        upstream.write(
          pending.replace(/^GET http:\/\/[^/]+/, "GET ").replace("\r\n\r\n", "\r\nConnection: close\r\n\r\n"),
        );
      }
      upstream.pipe(client);
      client.pipe(upstream);
      client.resume();
    });
    upstream.on("error", () => client.destroy());
    client.on("close", () => upstream.destroy());
  });
});

beforeAll(async () => {
  cert = selfSignedCertificate(["DNS:site.test"]);
  plain = await serveFixture("http-basics");
  secure = await serveFixture("http-basics", cert);
  await new Promise<void>((resolve) => proxy.listen(0, "127.0.0.1", resolve));
  const address = proxy.address();
  if (!address || typeof address === "string") throw new Error("missing proxy port");
  endpoint = "127.0.0.1:" + address.port;
});
afterAll(async () => {
  for (const socket of sockets) socket.destroy();
  proxy.close();
  await plain.stop();
  await secure.stop();
  cert.remove();
});

beforeEach(async () => {
  heads.length = requests.length = 0;
  kasumi = await launch({ SSL_CERT_FILE: cert.cert, KASUMI_RESOLVE: "*.test=127.0.0.1" });
});
afterEach(() => kasumi.close());

async function start(settings: object, acceptInsecureCerts = false) {
  const result = await kasumi.bidi.send("session.new", {
    capabilities: { alwaysMatch: { acceptInsecureCerts }, firstMatch: [{ proxy: settings }] },
  });
  expect(result.capabilities.proxy).toEqual(settings);
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
}

const navigate = (url: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });

async function title() {
  const result = await kasumi.bidi.send("script.evaluate", {
    target: { context },
    expression: "document.title",
    awaitPromise: false,
  });
  return result.result.value;
}

test("HTTP uses absolute form, preserves Host and strips the fragment", async () => {
  await start({ proxyType: "manual", httpProxy: endpoint });
  await navigate("http://site.test:8099/length?q=1#fragment");
  expect(await title()).toBe("Content-Length");
  expect(heads[0]).toStartWith("GET http://site.test:8099/length?q=1 HTTP/1.1\r\nHost: site.test:8099\r\n");
  expect(requests[0]!.target).toBe("/length?q=1");
});

test("noProxy bypasses the proxy for matching hosts only", async () => {
  await start({ proxyType: "manual", httpProxy: endpoint, noProxy: ["127.0.0.1", ".local.test"] });
  await navigate(plain.origin + "/length");
  await navigate("http://a.local.test:" + plain.port + "/length");
  expect(heads).toHaveLength(0);
  await navigate("http://notlocal.test/length");
  expect(heads).toHaveLength(1);
});

test("a new direct session does not use the previous proxy", async () => {
  await start({ proxyType: "manual", httpProxy: endpoint });
  await navigate(plain.origin + "/length");
  await kasumi.bidi.send("session.end");
  await start({ proxyType: "direct" });
  await navigate(plain.origin + "/length");
  expect(heads).toHaveLength(1);
  expect(requests).toHaveLength(2);
});

const tls = ["linux", "darwin"].includes(process.platform) ? test : test.skip;
tls("HTTPS uses CONNECT, then TLS to the origin, also for scripts", async () => {
  await start({ proxyType: "manual", sslProxy: endpoint }, true);
  await navigate("https://site.test:8443/slow-scripts?count=2&ms=0");
  expect(await title()).toBe("01");
  expect(heads.length).toBeGreaterThan(0);
  for (const head of heads) {
    expect(head).toStartWith("CONNECT site.test:8443 ");
    expect(head).not.toContain("slow-scripts");
  }
  expect(requests[0]!.headers.host).toBe("site.test:8443");
});

tls("a rejected CONNECT fails without sending the origin request", async () => {
  await start({ proxyType: "manual", sslProxy: endpoint }, true);
  await expect(navigate("https://denied.test/length")).rejects.toMatchObject({ code: "unknown error" });
  expect(heads[0]).toStartWith("CONNECT denied.test:443 ");
  expect(requests).toHaveLength(0);
});

const linux = process.platform === "linux" ? test : test.skip;
linux("TLS verifies the destination name inside the tunnel and reuses it", async () => {
  await start({ proxyType: "manual", sslProxy: endpoint });
  await navigate("https://site.test/length");
  await navigate("https://site.test/chunked");
  expect(heads).toHaveLength(1);
  await expect(navigate("https://wrong.test/length")).rejects.toMatchObject({ code: "unknown error" });
  expect(requests).toHaveLength(2);
});

test.each([
  {},
  { proxyType: "unknown" },
  { proxyType: "manual", httpProxy: "http://host:80" },
  { proxyType: "manual", sslProxy: "host:65536" },
  { proxyType: "manual", noProxy: [1] },
  { proxyType: "manual", extra: true },
  { proxyType: "manual", socksProxy: "host:80" },
])("invalid proxy configuration %j", async (proxy) => {
  await expect(kasumi.bidi.send("session.new", { capabilities: { alwaysMatch: { proxy } } }))
    .rejects.toMatchObject({ code: "invalid argument" });
});

test("proxy cannot appear in both alwaysMatch and firstMatch", async () => {
  const proxy = { proxyType: "direct" };
  await expect(
    kasumi.bidi.send("session.new", {
      capabilities: { alwaysMatch: { proxy }, firstMatch: [{ proxy }] },
    }),
  ).rejects.toMatchObject({ code: "invalid argument" });
});

test("alwaysMatch applies the proxy to a matching firstMatch entry", async () => {
  const proxy = { proxyType: "manual", httpProxy: endpoint };
  const result = await kasumi.bidi.send("session.new", {
    capabilities: { alwaysMatch: { proxy }, firstMatch: [{ acceptInsecureCerts: true }] },
  });
  expect(result.capabilities.proxy).toEqual(proxy);
  expect(result.capabilities.acceptInsecureCerts).toBe(true);
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
  await navigate("http://site.test/length");
  expect(await title()).toBe("Content-Length");
  expect(heads).toHaveLength(1);
});

test("unsupported proxy types require a supported alternative", async () => {
  const unsupported = { proxy: { proxyType: "autodetect" } };
  await expect(kasumi.bidi.send("session.new", { capabilities: { alwaysMatch: unsupported } }))
    .rejects.toMatchObject({ code: "session not created" });
  const proxy = { proxyType: "manual", httpProxy: endpoint };
  const result = await kasumi.bidi.send("session.new", {
    capabilities: { firstMatch: [unsupported, { proxy }] },
  });
  expect(result.capabilities.proxy).toEqual(proxy);
});
