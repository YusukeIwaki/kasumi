// Exercise both orders of the command response and the event without sleeps.
import { expect, test } from "bun:test";
import { clickAndWaitForLoad } from "./actions";
import { BidiClient, type Json } from "./bidi";

function connection() {
  const socket = new EventTarget();
  const commands: Json[] = [];
  const send = (data: string) => { commands.push(JSON.parse(data)); };
  const close = () => socket.dispatchEvent(new Event("close"));
  const bidi = new BidiClient(Object.assign(socket, { send, close }) as unknown as WebSocket);
  const receive = (data: Json) => socket.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(data) }));
  const event = (context: string, navigation: string, name = "load") =>
    receive({ type: "event", method: "browsingContext." + name, params: { context, navigation } });
  const answer = async (method: string, fail = false) => {
    const command = commands.shift();
    expect(command?.method).toBe("input." + method);
    receive({ id: command!.id, type: fail ? "error" : "success", result: {}, error: "failed", message: "bad click" });
    await Promise.resolve();
  };
  return { bidi, event, answer, close };
}

for (const order of ["before perform", "before release", "after release"]) {
  test("load " + order + " waits for both the right navigation and the click", async () => {
    const { bidi, event, answer } = connection();
    event("tab", "old");
    let done = false;
    const result = clickAndWaitForLoad(bidi, "tab", {}).then(() => { done = true; });
    event("tab", "new", "navigationStarted");
    event("other", "new");
    event("frame", "new");
    event("tab", "old");
    if (order === "before perform") event("tab", "new");
    await answer("performActions");
    if (order === "before release") event("tab", "new");
    expect(done).toBe(false);
    await answer("releaseActions");
    if (order === "after release") {
      await Bun.sleep(0);
      expect(done).toBe(false);
      event("tab", "new");
    }
    await result;
    expect((await bidi.waitForEvent("browsingContext.load")).params.navigation).toBe("old");
  });
}

test("failed clicks, disconnects and timeouts cancel the load waiter", async () => {
  const { bidi, event, answer, close } = connection();
  const failed = clickAndWaitForLoad(bidi, "tab", {});
  await answer("performActions", true);
  await expect(failed).rejects.toThrow("bad click");
  const timeout = clickAndWaitForLoad(bidi, "tab", {}, 20);
  await answer("performActions");
  await answer("releaseActions");
  await expect(timeout).rejects.toThrow("timed out");
  const closed = clickAndWaitForLoad(bidi, "tab", {});
  await answer("performActions");
  await answer("releaseActions");
  close();
  await expect(closed).rejects.toThrow("connection closed");
  event("tab", "late");
});

test("an early load does not disable the input timeout", async () => {
  const { bidi, event } = connection();
  const result = clickAndWaitForLoad(bidi, "tab", {}, 20);
  event("tab", "new");
  await expect(result).rejects.toThrow("timed out");
});
