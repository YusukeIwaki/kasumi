// A connection can be lost before it answers anything. A request that is safe
// to repeat is sent once more on a new connection; any other request fails.

import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { createServer, type Socket } from "node:net";
import { type Kasumi, launchWithSession } from "../support/kasumi";

/** The request lines the server saw, in order. */
const seen: string[] = [];
/** How many connections are still to be dropped without an answer, per path. */
const drops = new Map<string, number>();
const sockets = new Set<Socket>();

const PAGE = `<!doctype html><title>page</title><script>
  globalThis.post = (path) => fetch(path, { method: "POST", body: "x" }).then((r) => r.text(), (e) => "failed");
</script>`;

const server = createServer((socket) => {
  sockets.add(socket);
  socket.on("error", () => socket.destroy());
  socket.on("close", () => sockets.delete(socket));
  let pending = "";
  socket.on("data", (chunk) => {
    pending += chunk.toString();
    const end = pending.indexOf("\r\n\r\n");
    if (end < 0) return;
    const [method, path] = pending.split(" ") as [string, string];
    if (method === "POST" && pending.length < end + 5) return;
    seen.push(`${method} ${path}`);
    pending = "";
    const left = drops.get(path) ?? 0;
    if (left > 0) {
      drops.set(path, left - 1);
      socket.destroy();
      return;
    }
    const body = method === "POST" ? "posted" : PAGE;
    // Every exchange gets its own connection, so none of them is a reused one.
    socket.end(
      `HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n${body}`,
    );
  });
});

let origin: string;
beforeAll(async () => {
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("no port");
  origin = `http://127.0.0.1:${address.port}`;
});
afterAll(() => {
  for (const socket of sockets) socket.destroy();
  server.close();
});

let kasumi: Kasumi;
let context: string;
beforeEach(async () => {
  seen.length = 0;
  drops.clear();
  kasumi = await launchWithSession();
  ({ context } = await kasumi.bidi.send("browsingContext.create", { type: "tab" }));
});
afterEach(() => kasumi.close());

const navigate = (path: string) =>
  kasumi.bidi.send("browsingContext.navigate", { context, url: origin + path, wait: "complete" });

async function evaluate(expression: string) {
  const result = await kasumi.bidi.send("script.evaluate", {
    expression,
    target: { context },
    awaitPromise: true,
  });
  return result.result.value;
}

test("a GET that a new connection lost is sent once more", async () => {
  drops.set("/once", 1);
  await navigate("/once");
  expect(await evaluate("document.title")).toBe("page");
  expect(seen).toEqual(["GET /once", "GET /once"]);
});

test("a GET that is lost twice fails", async () => {
  drops.set("/twice", 2);
  const error = await navigate("/twice").catch((error) => error);
  expect(error.code).toBe("unknown error");
  expect(seen).toEqual(["GET /twice", "GET /twice"]);
});

test("a POST that a new connection lost after it was sent is not sent again", async () => {
  await navigate("/page");
  drops.set("/post", 1);
  expect(await evaluate("post('/post')")).toBe("failed");
  expect(await evaluate("post('/post')")).toBe("posted");
  expect(seen).toEqual(["GET /page", "POST /post", "POST /post"]);
});
