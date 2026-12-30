import { afterEach, beforeEach, expect, test } from "bun:test";
import { BidiError } from "../support/bidi";
import { type Kasumi, launch } from "../support/kasumi";

let kasumi: Kasumi;
beforeEach(async () => {
  kasumi = await launch();
});
afterEach(() => kasumi.close());

test("session.status reports ready before a session exists", async () => {
  expect(await kasumi.bidi.send("session.status")).toMatchObject({ ready: true });
});

test("session.new returns the capabilities of kasumi", async () => {
  const result = await kasumi.bidi.send("session.new", { capabilities: {} });
  expect(result.sessionId).toBeString();
  expect(result.capabilities).toMatchObject({ browserName: "kasumi", acceptInsecureCerts: false });
  expect(await kasumi.bidi.send("session.status")).toMatchObject({ ready: false });
});

test("a second session.new fails with session not created", async () => {
  await kasumi.bidi.send("session.new", { capabilities: {} });
  const error = await kasumi.bidi.send("session.new", { capabilities: {} }).catch((e) => e);
  expect(error).toBeInstanceOf(BidiError);
  expect(error.code).toBe("session not created");
});

test("commands before session.new fail with invalid session id", async () => {
  const error = await kasumi.bidi.send("browsingContext.getTree").catch((e) => e);
  expect(error.code).toBe("invalid session id");
});

test("session.end allows a new session", async () => {
  await kasumi.bidi.send("session.new", { capabilities: {} });
  await kasumi.bidi.send("session.end");
  await kasumi.bidi.send("session.new", { capabilities: {} });
});

test("an unknown command fails with unknown command", async () => {
  await kasumi.bidi.send("session.new", { capabilities: {} });
  const error = await kasumi.bidi.send("nonexistent.command").catch((e) => e);
  expect(error.code).toBe("unknown command");
});

test("a message that is not JSON fails with invalid argument and a null id", async () => {
  expect(await kasumi.bidi.sendRaw("not json")).toMatchObject({
    type: "error",
    id: null,
    error: "invalid argument",
  });
});

test("browser.close terminates the process", async () => {
  await kasumi.bidi.send("session.new", { capabilities: {} });
  await kasumi.bidi.send("browser.close");
  expect(await kasumi.exited).toBe(0);
});
