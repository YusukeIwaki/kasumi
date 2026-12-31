// HTTPS, against the http-basics fixture served with a self-signed certificate.
//
// TLS comes from the operating system: OpenSSL on Linux, Network.framework on
// macOS. Other platforms are not hooked up yet (docs/architecture.md, "TLS").

import { afterAll, afterEach, beforeAll, beforeEach, expect, test as anywhere } from "bun:test";
import { requests } from "../../fixtures/http-basics/server";
import { type Kasumi, launch, launchWithSession } from "../support/kasumi";
import {
  type Certificate,
  type FixtureServer,
  selfSignedCertificate,
  serveFixture,
} from "../support/server";

const supported = process.platform === "linux" || process.platform === "darwin";
const test = supported ? anywhere : anywhere.skip;

let certificate: Certificate;
let server: FixtureServer;
beforeAll(async () => {
  if (!supported) return;
  // The certificate names the address, not "localhost".
  certificate = selfSignedCertificate(["IP:127.0.0.1", "DNS:kasumi.test"]);
  server = await serveFixture("http-basics", certificate);
});
afterAll(async () => {
  await server?.stop();
  certificate?.remove();
});

let kasumi: Kasumi;
let context: string;
beforeEach(() => {
  requests.length = 0;
});
afterEach(() => kasumi?.close());

async function start(capabilities: Record<string, unknown>, env: Record<string, string> = {}) {
  kasumi = await launchWithSession(capabilities, env);
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
}

const navigate = (url: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url, wait: "complete" });

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: false,
  });
  return result.result.value;
}

test("with acceptInsecureCerts, a site with a self-signed certificate opens", async () => {
  await start({ acceptInsecureCerts: true });
  const result = await navigate(`${server.origin}/length`);
  expect(result.url).toBe(`${server.origin}/length`);
  expect(await evaluate("document.title")).toBe("Content-Length");
  expect(await evaluate("location.href")).toBe(`${server.origin}/length`);
  expect(requests[0]!.headers.host).toBe(`127.0.0.1:${server.port}`);
});

test("without acceptInsecureCerts, a site with a self-signed certificate does not open", async () => {
  await start({});
  await kasumi.bidi.send("session.subscribe", { events: ["browsingContext"] });
  const error = await navigate(`${server.origin}/length`).catch((e) => e);
  expect(error.code).toBe("unknown error");
  expect(error.message).toContain("certificate");
  await kasumi.bidi.waitForEvent("browsingContext.navigationFailed");
  expect(requests).toHaveLength(0);
  expect(await evaluate("location.href")).toBe("about:blank");
});

test("acceptInsecureCerts: false does not accept the certificate either", async () => {
  await start({ acceptInsecureCerts: false });
  const error = await navigate(`${server.origin}/length`).catch((e) => e);
  expect(error.code).toBe("unknown error");
});

test("session.new reports acceptInsecureCerts as it was asked for", async () => {
  kasumi = await launch();
  const result = await kasumi.bidi.send("session.new", {
    capabilities: { alwaysMatch: { acceptInsecureCerts: true } },
  });
  expect(result.capabilities.acceptInsecureCerts).toBe(true);
});

test("session.new takes acceptInsecureCerts from firstMatch too", async () => {
  kasumi = await launch();
  const result = await kasumi.bidi.send("session.new", {
    capabilities: { firstMatch: [{ acceptInsecureCerts: true }] },
  });
  expect(result.capabilities.acceptInsecureCerts).toBe(true);
});

test("session.new rejects an acceptInsecureCerts that is not a boolean", async () => {
  kasumi = await launch();
  const error = await kasumi.bidi
    .send("session.new", { capabilities: { alwaysMatch: { acceptInsecureCerts: "yes" } } })
    .catch((e) => e);
  expect(error.code).toBe("invalid argument");
});

test.each(["/chunked", "/close", "/missing"])("%s is read over TLS", async (path) => {
  await start({ acceptInsecureCerts: true });
  await navigate(server.origin + path);
  expect(await evaluate("document.querySelectorAll('h1').length")).toBe(1);
});

test("subresources of an https page load over TLS", async () => {
  await start({ acceptInsecureCerts: true });
  await navigate(`${server.origin}/slow-scripts?count=3&ms=0`);
  expect(await evaluate("document.title")).toBe("012");
  expect(requests.map((request) => request.target)).toContain("/slow.js?ms=0&mark=2");
});

test("TLS connections are reused", async () => {
  await start({ acceptInsecureCerts: true });
  await navigate(`${server.origin}/length`);
  await navigate(`${server.origin}/chunked`);
  expect(requests[1]!.port).toBe(requests[0]!.port);
});

test("a host name is resolved, and sent to the server", async () => {
  await start({ acceptInsecureCerts: true });
  await navigate(`https://localhost:${server.port}/length`);
  expect(await evaluate("document.title")).toBe("Content-Length");
  expect(requests[0]!.headers.host).toBe(`localhost:${server.port}`);
});

test("an http page and an https page of the same server address are different origins", async () => {
  await start({ acceptInsecureCerts: true });
  // Plain HTTP to a TLS port gets no HTTP response.
  const error = await navigate(`http://127.0.0.1:${server.port}/length`).catch((e) => e);
  expect(error.code).toBe("unknown error");
  await navigate(`${server.origin}/length`);
  expect(await evaluate("document.title")).toBe("Content-Length");
});

// OpenSSL finds the trusted certificates through SSL_CERT_FILE. On macOS they
// are in the keychain, which a test cannot add to without changing the
// system, so trusted certificates are only tested on Linux.
const withTrustStore = process.platform === "linux" ? anywhere : anywhere.skip;

withTrustStore("a certificate the system trusts is accepted without acceptInsecureCerts", async () => {
  await start({}, { SSL_CERT_FILE: certificate.cert });
  await navigate(`${server.origin}/length`);
  expect(await evaluate("document.title")).toBe("Content-Length");
});

withTrustStore("a trusted certificate for another name is not accepted", async () => {
  await start({}, { SSL_CERT_FILE: certificate.cert });
  const error = await navigate(`https://localhost:${server.port}/length`).catch((e) => e);
  expect(error.code).toBe("unknown error");
  expect(error.message).toContain("certificate");
});
