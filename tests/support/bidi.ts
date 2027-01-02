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
  private waiters = new Set<{
    matches(event: BidiEvent): boolean;
    resolve(event: BidiEvent): void;
    reject(error: Error): void;
  }>();
  /** Every event received so far, oldest first. */
  readonly events: BidiEvent[] = [];

  onReceive?: (data: string) => void;

  constructor(private socket: WebSocket) {
    socket.addEventListener("message", (message) => {
      const data = String(message.data);
      this.onReceive?.(data);
      this.onMessage(JSON.parse(data));
    });
    socket.addEventListener("close", () => {
      for (const { reject } of this.pending.values()) reject(new Error("connection closed"));
      this.pending.clear();
      for (const waiter of this.waiters) waiter.reject(new Error("connection closed"));
      this.waiters.clear();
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
  send(method: string, params: Json = {}, signal?: AbortSignal): Promise<Json> {
    const id = this.nextId++;
    const abort = () => this.pending.get(id)?.reject(signal!.reason);
    const result = new Promise<Json>((resolve, reject) => {
      signal?.throwIfAborted();
      this.pending.set(id, { resolve, reject });
      signal?.addEventListener("abort", abort);
      this.socket.send(JSON.stringify({ id, method, params }));
    });
    return signal ? result.finally(() => {
      this.pending.delete(id);
      signal.removeEventListener("abort", abort);
    }) : result;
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
    return this.waitForNextEvent(event => event.method === method);
  }

  /** Observe only events delivered after registration. */
  waitForNextEvent(matches: (event: BidiEvent) => boolean, signal?: AbortSignal): Promise<BidiEvent> {
    return new Promise((resolve, reject) => {
      signal?.throwIfAborted();
      const remove = () => {
        this.waiters.delete(waiter);
        signal?.removeEventListener("abort", abort);
      };
      const abort = () => { remove(); reject(signal!.reason); };
      const waiter = {
        matches,
        resolve(event: BidiEvent) { remove(); resolve(event); },
        reject(error: Error) { remove(); reject(error); },
      };
      this.waiters.add(waiter);
      signal?.addEventListener("abort", abort);
    });
  }

  close(): void {
    this.socket.close();
  }

  private onMessage(message: Json): void {
    if (message.type === "event") {
      const event = { method: message.method, params: message.params };
      this.events.push(event);
      for (const waiter of this.waiters) {
        if (waiter.matches(event)) waiter.resolve(event);
      }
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
