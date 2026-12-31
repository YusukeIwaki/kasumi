// A connection is kept for the next request to the same server, but not
// forever: after a while without one, kasumi closes it.
//
// The engine normally keeps a connection for five minutes, as Chromium does;
// the tests shorten that.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { type Kasumi, launchWithSession } from "../support/kasumi";
import { type RawServer, serveRaw } from "../support/raw_server";

const IDLE = 300;

let server: RawServer;
let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  server = serveRaw(
    () => ({ contentType: "text/html; charset=utf-8", body: "<!doctype html><title>t</title>" }),
    { keepAlive: true },
  );
  kasumi = await launchWithSession({}, { KASUMI_IDLE_CONNECTION_MS: String(IDLE) });
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(async () => {
  await kasumi.close();
  server.stop();
});

const navigate = (path: string) =>
  kasumi.bidi.send("browsingContext.navigate", {
    context,
    url: server.origin + path,
    wait: "complete",
  });

test("a connection is reused while it has not been idle for long", async () => {
  await navigate("/first");
  await Bun.sleep(IDLE / 3);
  await navigate("/second");

  expect(server.ports[1]).toBe(server.ports[0]!);
  expect(server.closed()).toBe(0);
});

test("a connection that stays idle is closed", async () => {
  await navigate("/first");
  expect(server.closed()).toBe(0);

  // No command is sent in the meantime: the engine wakes up for this itself.
  await Bun.sleep(IDLE * 2);
  expect(server.closed()).toBe(1);
});

test("the idle time starts again with every response", async () => {
  await navigate("/first");
  await Bun.sleep((IDLE * 2) / 3);
  await navigate("/second");
  await Bun.sleep((IDLE * 2) / 3);
  // Longer than the idle time since the first response, shorter since the second.
  expect(server.closed()).toBe(0);
  await navigate("/third");
  expect(new Set(server.ports).size).toBe(1);
});

test("after an idle connection was closed, the next request opens another", async () => {
  await navigate("/first");
  await Bun.sleep(IDLE * 2);
  const result = await navigate("/second");

  expect(result.url).toBe(`${server.origin}/second`);
  expect(server.targets).toEqual(["/first", "/second"]);
  expect(server.ports[1]).not.toBe(server.ports[0]!);
});
