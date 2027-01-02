// A minimal WebDriver BiDi client. Tests talk to kasumi only through this.

export type Json = Record<string, any>;

export class BidiError extends Error {
  constructor(
    /** The BiDi error code, e.g. "unknown command". */
    readonly code: string,
    message: string,
  ) {
    super(`${code}: ${message}`);
  }
}

export interface BidiEvent {
  method: string;
  params: Json;
}

export class BidiClient {
  private nextId = 1;
  private pending = new Map<number, { resolve(result: Json): void; reject(error: Error): void }>();
  private waiters: { method: string; resolve(event: BidiEvent): void }[] = [];
  /** Every event received so far, oldest first. */
  readonly events: BidiEvent[] = [];

  onReceive?: (data: string) => void;

  private constructor(private socket: WebSocket) {
    socket.addEventListener("message", (message) => {
      const data = String(message.data);
      this.onReceive?.(data);
      this.onMessage(JSON.parse(data));
    });
    socket.addEventListener("close", () => {
      for (const { reject } of this.pending.values()) reject(new Error("connection closed"));
      this.pending.clear();
    });
  }

  static connect(url: string): Promise<BidiClient> {
    return new Promise((resolve, reject) => {
      const socket = new WebSocket(url);
      socket.addEventListener("open", () => resolve(new BidiClient(socket)));
      socket.addEventListener("error", () => reject(new Error(`cannot connect to ${url}`)));
    });
  }

  /** Sends a command and resolves with its result, or rejects with a BidiError. */
  send(method: string, params: Json = {}): Promise<Json> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.socket.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Sends raw text and resolves with the next message that has no known id. */
  sendRaw(text: string): Promise<Json> {
    return new Promise((resolve) => {
      this.rawWaiter = resolve;
      this.socket.send(text);
    });
  }
  private rawWaiter?: (message: Json) => void;

  /** Resolves with the first event named `method`, including ones already received. */
  waitForEvent(method: string): Promise<BidiEvent> {
    const seen = this.events.find((event) => event.method === method);
    if (seen) return Promise.resolve(seen);
    return new Promise((resolve) => this.waiters.push({ method, resolve }));
  }

  close(): void {
    this.socket.close();
  }

  private onMessage(message: Json): void {
    if (message.type === "event") {
      const event = { method: message.method, params: message.params };
      this.events.push(event);
      this.waiters = this.waiters.filter((waiter) => {
        if (waiter.method !== event.method) return true;
        waiter.resolve(event);
        return false;
      });
      return;
    }
    const pending = this.pending.get(message.id);
    if (!pending) {
      this.rawWaiter?.(message);
      this.rawWaiter = undefined;
      return;
    }
    this.pending.delete(message.id);
    if (message.type === "success") pending.resolve(message.result);
    else pending.reject(new BidiError(message.error, message.message));
  }
}
