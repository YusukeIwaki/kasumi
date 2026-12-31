// A TCP server that records request targets exactly as they arrive on the
// wire, and what happens to its connections. Bun.serve normalizes the URL
// before a handler sees it, which hides what the browser's URL parser
// produced, and does not show connections at all.

export interface RawServer {
  /** e.g. "http://127.0.0.1:41234" (no trailing slash) */
  origin: string;
  port: number;
  /** The request target of every request received, oldest first. */
  targets: string[];
  /** The client's port for every request received: the same for requests on one connection. */
  ports: number[];
  /** How many connections have been closed, by either side. */
  closed(): number;
  stop(): void;
}

export interface RawResponse {
  contentType: string;
  body: string | Uint8Array;
}

/**
 * `respond` is given the request target and returns what to answer with.
 * With `keepAlive`, connections stay open for further requests; otherwise the
 * server closes each one after its response.
 */
export function serveRaw(
  respond: (target: string) => RawResponse,
  { keepAlive = false } = {},
): RawServer {
  const targets: string[] = [];
  const ports: number[] = [];
  let closed = 0;
  const server = Bun.listen<{ received: string }>({
    hostname: "127.0.0.1",
    port: 0,
    socket: {
      open(socket) {
        socket.data = { received: "" };
      },
      close() {
        closed++;
      },
      data(socket, data) {
        socket.data.received += data.toString("latin1");
        if (!socket.data.received.includes("\r\n\r\n")) return;
        const target = socket.data.received.split("\r\n")[0]!.split(" ")[1]!;
        targets.push(target);
        ports.push(socket.remotePort);
        socket.data.received = "";
        const { contentType, body } = respond(target);
        const bytes = typeof body === "string" ? new TextEncoder().encode(body) : body;
        socket.write(
          `HTTP/1.1 200 OK\r\nContent-Type: ${contentType}\r\n` +
            `Content-Length: ${bytes.length}\r\n` +
            (keepAlive ? "\r\n" : "Connection: close\r\n\r\n"),
        );
        socket.write(bytes);
        if (!keepAlive) socket.end();
      },
    },
  });
  return {
    origin: `http://127.0.0.1:${server.port}`,
    port: server.port,
    targets,
    ports,
    closed: () => closed,
    stop: () => server.stop(true),
  };
}
