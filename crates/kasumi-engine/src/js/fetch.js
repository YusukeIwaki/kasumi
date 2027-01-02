// Compiled on first use. Capture the same private bindings as the prelude,
// even if the page has since replaced the corresponding globals.
(function makeFetch(
    call, ID, Element, EventTarget, Event, DOMException, URL, URLSearchParams,
    locationObject, interfaceOf, handlerSlot, currentHandler
) {
    "use strict";
    const INTERNAL = Symbol("internal");
    const immutable = new WeakSet();
    const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

    // Fetch §5.2
    class Headers {
      // Pairs of a lowercase name and a value, in the order they were added.
      #list = [];
      constructor(init = undefined) {
        if (init == null) return;
        if (init instanceof Headers) {
          for (const [name, value] of init.#list) this.append(name, value);
        } else if (typeof init[Symbol.iterator] === "function") {
          for (const pair of init) {
            const [name, value, ...rest] = pair;
            if (value === undefined || rest.length > 0) throw new TypeError("Failed to construct 'Headers': Invalid value");
            this.append(name, value);
          }
        } else {
          for (const name of Object.keys(init)) this.append(name, init[name]);
        }
      }
      #check(name, value = "") {
        if (immutable.has(this)) throw new TypeError("Headers are immutable");
        name = String(name);
        if (!TOKEN.test(name)) throw new TypeError(`Invalid name`);
        value = String(value).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
        if (/[\0\n\r]/.test(value)) throw new TypeError(`Invalid value`);
        return [name.toLowerCase(), value];
      }
      append(name, value) {
        this.#list.push(this.#check(name, value));
      }
      delete(name) {
        [name] = this.#check(name);
        this.#list = this.#list.filter(([existing]) => existing !== name);
      }
      get(name) {
        name = String(name).toLowerCase();
        if (!TOKEN.test(name)) throw new TypeError(`Invalid name`);
        const values = this.#list.filter(([existing]) => existing === name).map(([, value]) => value);
        return values.length === 0 ? null : values.join(", ");
      }
      getSetCookie() {
        return this.#list.filter(([name]) => name === "set-cookie").map(([, value]) => value);
      }
      has(name) {
        return this.get(name) !== null;
      }
      set(name, value) {
        [name, value] = this.#check(name, value);
        const first = this.#list.findIndex(([existing]) => existing === name);
        if (first === -1) return void this.#list.push([name, value]);
        this.#list[first][1] = value;
        this.#list = this.#list.filter(([existing], index) => existing !== name || index === first);
      }
      // "sort and combine": by name, the values of one name joined.
      *entries() {
        const names = [...new Set(this.#list.map(([name]) => name))].sort();
        for (const name of names) yield [name, this.get(name)];
      }
      *keys() {
        for (const [name] of this.entries()) yield name;
      }
      *values() {
        for (const [, value] of this.entries()) yield value;
      }
      [Symbol.iterator]() {
        return this.entries();
      }
      forEach(callback, thisArg = undefined) {
        for (const [name, value] of this.entries()) callback.call(thisArg, value, name, this);
      }
    }

    // DOM §3.1, §3.2
    class AbortSignal extends EventTarget {
      #aborted = false;
      #reason = undefined;
      onabort = null;
      constructor(key) {
        if (key !== INTERNAL) throw new TypeError("Illegal constructor");
        super();
      }
      get aborted() {
        return this.#aborted;
      }
      get reason() {
        return this.#reason;
      }
      throwIfAborted() {
        if (this.#aborted) throw this.#reason;
      }
      [INTERNAL](reason) {
        if (this.#aborted) return;
        this.#aborted = true;
        this.#reason = reason === undefined ? new DOMException("signal is aborted without reason", "AbortError") : reason;
        const event = new Event("abort");
        if (typeof this.onabort === "function") this.onabort(event);
        this.dispatchEvent(event);
      }
      static abort(reason = undefined) {
        const signal = new AbortSignal(INTERNAL);
        signal[INTERNAL](reason);
        return signal;
      }
      static timeout(milliseconds) {
        const signal = new AbortSignal(INTERNAL);
        setTimeout(() => signal[INTERNAL](new DOMException("signal timed out", "TimeoutError")), milliseconds);
        return signal;
      }
    }
    class AbortController {
      #signal = new AbortSignal(INTERNAL);
      get signal() {
        return this.#signal;
      }
      abort(reason = undefined) {
        this.#signal[INTERNAL](reason);
      }
    }

    // ---- Bytes ----
    //
    // Between here and the engine, bytes travel as "binary strings": one
    // character for each byte. Bodies are kept that way too.
    const toBinary = (bytes) => {
      let binary = "";
      for (let at = 0; at < bytes.length; at += 8192) binary += String.fromCharCode.apply(null, bytes.subarray(at, at + 8192));
      return binary;
    };
    const fromBinary = (binary) => {
      const bytes = new Uint8Array(binary.length);
      for (let at = 0; at < binary.length; at++) bytes[at] = binary.charCodeAt(at);
      return bytes;
    };
    // The bytes of a BufferSource, as a binary string.
    const binaryOf = (source) => {
      if (source instanceof ArrayBuffer) return toBinary(new Uint8Array(source));
      if (ArrayBuffer.isView(source)) return toBinary(new Uint8Array(source.buffer, source.byteOffset, source.byteLength));
      return null;
    };
    // A surrogate without its other half is encoded as U+FFFD.
    const encodeUtf8 = (text) => call("utf8Encode", String(text).replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, "\ufffd"));
    // Encoding §6 "UTF-8 decode": a byte order mark at the start is dropped.
    const decodeUtf8 = (binary) => call("utf8Decode", binary, false, false);

    // Encoding §8. UTF-8 is the only encoding there is here (the decision of
    // #42), so that is the only label a decoder can be made for.
    class TextEncoder {
      get encoding() {
        return "utf-8";
      }
      encode(text = "") {
        return fromBinary(encodeUtf8(text));
      }
      encodeInto(text, destination) {
        let [read, written] = [0, 0];
        for (const character of String(text)) {
          const bytes = fromBinary(encodeUtf8(character));
          if (written + bytes.length > destination.length) break;
          destination.set(bytes, written);
          written += bytes.length;
          read += character.length;
        }
        return { read, written };
      }
    }
    class TextDecoder {
      #fatal;
      #ignoreBOM;
      // The bytes of a character that has not arrived whole (`stream`).
      #held = "";
      #started = false;
      constructor(label = "utf-8", options = {}) {
        if (!["utf-8", "utf8", "unicode-1-1-utf-8", "unicode11utf8", "unicode20utf8", "x-unicode20utf8"].includes(String(label).trim().toLowerCase())) {
          throw new RangeError(`Failed to construct 'TextDecoder': The encoding label provided ('${label}') is invalid.`);
        }
        this.#fatal = Boolean(options.fatal);
        this.#ignoreBOM = Boolean(options.ignoreBOM);
      }
      get encoding() {
        return "utf-8";
      }
      get fatal() {
        return this.#fatal;
      }
      get ignoreBOM() {
        return this.#ignoreBOM;
      }
      decode(input = undefined, options = {}) {
        let binary = this.#held + (input === undefined ? "" : (binaryOf(input) ?? ""));
        this.#held = "";
        if (options.stream) {
          // Keep back the start of a character whose end is still to come.
          let lead = binary.length - 1;
          while (lead >= 0 && lead > binary.length - 4 && (binary.charCodeAt(lead) & 0xc0) === 0x80) lead--;
          const first = lead >= 0 ? binary.charCodeAt(lead) : 0;
          const needed = first >= 0xf0 ? 4 : first >= 0xe0 ? 3 : first >= 0xc0 ? 2 : 1;
          if (lead >= 0 && binary.length - lead < needed) {
            this.#held = binary.slice(lead);
            binary = binary.slice(0, lead);
          }
        }
        const text = call("utf8Decode", binary, this.#fatal, this.#ignoreBOM || this.#started);
        this.#started = Boolean(options.stream) && (this.#started || binary.length > 0);
        return text;
      }
    }

    // ---- Streams ----
    //
    // Streams §4: default readers, piping, tee and async iteration.
    class ReadableStreamDefaultController {
      #stream;
      constructor(stream) {
        this.#stream = stream;
      }
      get desiredSize() {
        const state = this.#stream[INTERNAL];
        return state.error !== NONE ? null : state.closed ? 0 : state.highWaterMark - state.size;
      }
      enqueue(chunk) {
        const state = this.#stream[INTERNAL];
        if (state.closing || state.error !== NONE) throw new TypeError("Failed to execute 'enqueue' on 'ReadableStreamDefaultController': Cannot enqueue a chunk into a " + (state.error !== NONE ? "errored" : "closed") + " readable stream");
        const waiting = state.reads.shift();
        if (waiting) {
          waiting.resolve({ value: chunk, done: false });
        } else {
          let size = 1;
          try {
            size = Number(state.sizeOf(chunk));
          } catch (error) {
            this.error(error);
            throw error;
          }
          state.queue.push([chunk, size]);
          state.size += size;
        }
        state.pull();
      }
      close() {
        const state = this.#stream[INTERNAL];
        if (state.closing || state.error !== NONE) throw new TypeError("Failed to execute 'close' on 'ReadableStreamDefaultController': Cannot close a " + (state.error !== NONE ? "errored" : "closed") + " readable stream");
        state.closing = true;
        if (state.queue.length === 0) state.finish();
      }
      error(reason) {
        const state = this.#stream[INTERNAL];
        if (state.closed || state.error !== NONE) return;
        state.error = reason;
        state.queue = [];
        state.size = 0;
        for (const read of state.reads.splice(0)) read.reject(reason);
        state.settle?.reject(reason);
      }
    }
    // What no stream has as its error.
    const NONE = Symbol("no error");
    class ReadableStream {
      constructor(source = {}, strategy = {}) {
        if (source === null) throw new TypeError("Failed to construct 'ReadableStream': The provided value is not of type 'UnderlyingSource'.");
        if (source.type !== undefined) throw new TypeError("Failed to construct 'ReadableStream': byte streams are not supported");
        const controller = new ReadableStreamDefaultController(this);
        const state = (this[INTERNAL] = {
          queue: [],
          size: 0,
          highWaterMark: strategy.highWaterMark === undefined ? 1 : Number(strategy.highWaterMark),
          sizeOf: typeof strategy.size === "function" ? strategy.size : () => 1,
          reads: [],
          // The stream will end once its queue is empty; it has; with what error.
          closing: false,
          closed: false,
          error: NONE,
          reader: null,
          disturbed: false,
          started: false,
          pulling: false,
          again: false,
          // Asks the source for more, when more is wanted (Streams §4.9.3).
          pull: () => {
            if (!state.started || state.closing || state.error !== NONE) return;
            if (state.reads.length === 0 && state.highWaterMark - state.size <= 0) return;
            if (state.pulling) return void (state.again = true);
            state.pulling = true;
            let pulled;
            try {
              pulled = source.pull?.(controller);
            } catch (error) {
              return controller.error(error);
            }
            Promise.resolve(pulled).then(
              () => {
                state.pulling = false;
                if (state.again) {
                  state.again = false;
                  state.pull();
                }
              },
              (error) => controller.error(error),
            );
          },
          finish: () => {
            state.closed = true;
            for (const read of state.reads.splice(0)) read.resolve({ value: undefined, done: true });
            state.settle?.resolve(undefined);
          },
          cancel: (reason) => {
            state.disturbed = true;
            if (state.closed) return Promise.resolve(undefined);
            if (state.error !== NONE) return Promise.reject(state.error);
            state.queue = [];
            state.size = 0;
            state.closing = true;
            state.finish();
            return Promise.resolve()
              .then(() => source.cancel?.(reason))
              .then(() => undefined);
          },
        });
        Promise.resolve(source.start?.(controller)).then(
          () => {
            state.started = true;
            state.pull();
          },
          (error) => controller.error(error),
        );
      }
      get locked() {
        return this[INTERNAL].reader !== null;
      }
      cancel(reason = undefined) {
        if (this.locked) return Promise.reject(new TypeError("Failed to execute 'cancel' on 'ReadableStream': Cannot cancel a locked stream"));
        return this[INTERNAL].cancel(reason);
      }
      getReader(options = undefined) {
        if (options?.mode !== undefined) throw new TypeError("Failed to execute 'getReader' on 'ReadableStream': BYOB readers are not supported");
        return new ReadableStreamDefaultReader(this);
      }
      pipeThrough(pair, options = {}) {
        if (!(pair?.readable instanceof ReadableStream) || !(pair.writable instanceof WritableStream)
            || this.locked || pair.writable.locked) throw new TypeError("Invalid or locked stream");
        this.pipeTo(pair.writable, options).catch(() => {});
        return pair.readable;
      }
      async pipeTo(destination, options = {}) {
        if (!(destination instanceof WritableStream) || this.locked || destination.locked)
          throw new TypeError("Expected unlocked streams");
        const { preventClose, preventAbort, preventCancel, signal } = options;
        if (signal !== undefined && !(signal instanceof AbortSignal)) throw new TypeError("Invalid signal");
        const reader = this.getReader();
        const writer = destination.getWriter();
        // Keep only the current wait. Racing every chunk against the same
        // unresolved promise would retain a callback for every past read.
        let interrupt, stopped = NONE;
        const stop = reason => {
          stopped = reason;
          interrupt?.(reason);
        };
        const abort = () => stop(signal.reason);
        const wait = operation => new Promise((resolve, reject) => {
          interrupt = reject;
          operation.then(resolve, reject);
          if (stopped !== NONE) reject(stopped);
        });
        signal?.addEventListener("abort", abort);
        writer.closed.then(() => stop(new TypeError("Destination closed")), stop);
        let reading = true;
        try {
          if (signal?.aborted) throw signal.reason;
          while (true) {
            reading = false;
            await wait(writer.ready);
            reading = true;
            const { value, done } = await wait(reader.read());
            if (done) break;
            reading = false;
            await wait(writer.write(value));
          }
          if (!preventClose) await writer.close();
        } catch (error) {
          const shutdown = [];
          if (!preventCancel && (signal?.aborted || !reading || stopped !== NONE))
            shutdown.push(reader.cancel(error));
          if (!preventAbort && (signal?.aborted || (reading && stopped === NONE))) shutdown.push(writer.abort(error));
          await Promise.all(shutdown);
          throw error;
        } finally {
          interrupt = null;
          signal?.removeEventListener("abort", abort);
          reader.releaseLock();
          writer.releaseLock();
        }
      }
      tee() {
        const reader = this.getReader();
        const controllers = [];
        const cancelled = [false, false];
        let reading = false;
        const pull = () => {
          if (reading) return;
          reading = true;
          reader.read().then(
            ({ value, done }) => {
              reading = false;
              controllers.forEach((controller, index) => {
                if (cancelled[index]) return;
                if (done) controller.close();
                else controller.enqueue(value);
              });
            },
            (error) => controllers.forEach((controller) => controller.error(error)),
          );
        };
        const branch = (index) =>
          new ReadableStream({
            start(controller) {
              controllers[index] = controller;
            },
            pull,
            cancel(reason) {
              cancelled[index] = true;
              if (cancelled[1 - index]) return reader.cancel(reason);
            },
          });
        return [branch(0), branch(1)];
      }
      values(options = {}) {
        const reader = this.getReader();
        const finish = (result) => {
          reader.releaseLock();
          return result;
        };
        return {
          next: () =>
            reader.read().then(
              (result) => (result.done ? finish(result) : result),
              (error) => {
                reader.releaseLock();
                throw error;
              },
            ),
          return: (value) => {
            const done = options.preventCancel ? Promise.resolve() : reader.cancel(value);
            return done.then(() => finish({ value, done: true }));
          },
          [Symbol.asyncIterator]() {
            return this;
          },
        };
      }
      [Symbol.asyncIterator](options) {
        return this.values(options);
      }
      get [Symbol.toStringTag]() {
        return "ReadableStream";
      }
    }
    class ReadableStreamDefaultReader {
      #stream;
      #closed;
      constructor(stream) {
        if (!(stream instanceof ReadableStream)) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
        if (stream.locked) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': ReadableStreamDefaultReader constructor can only accept readable streams that are not yet locked to a reader");
        const state = stream[INTERNAL];
        this.#stream = stream;
        state.reader = this;
        this.#closed = new Promise((resolve, reject) => {
          if (state.closed) resolve(undefined);
          else if (state.error !== NONE) reject(state.error);
          else state.settle = { resolve, reject };
        });
        this.#closed.catch(() => {});
      }
      get closed() {
        return this.#closed;
      }
      read() {
        if (!this.#stream) return Promise.reject(new TypeError("This readable stream reader has been released and cannot be used to read from its previous owner stream"));
        const state = this.#stream[INTERNAL];
        state.disturbed = true;
        if (state.error !== NONE) return Promise.reject(state.error);
        if (state.queue.length > 0) {
          const [value, size] = state.queue.shift();
          state.size -= size;
          if (state.closing && state.queue.length === 0) state.finish();
          else state.pull();
          return Promise.resolve({ value, done: false });
        }
        if (state.closed) return Promise.resolve({ value: undefined, done: true });
        return new Promise((resolve, reject) => {
          state.reads.push({ resolve, reject });
          state.pull();
        });
      }
      cancel(reason = undefined) {
        if (!this.#stream) return Promise.reject(new TypeError("This readable stream reader has been released and cannot be used to cancel its previous owner stream"));
        return this.#stream[INTERNAL].cancel(reason);
      }
      releaseLock() {
        if (!this.#stream) return;
        const state = this.#stream[INTERNAL];
        const released = new TypeError("Releasing Default reader");
        for (const read of state.reads.splice(0)) read.reject(released);
        if (!state.closed && state.error === NONE) {
          state.settle?.reject(released);
          this.#closed = Promise.reject(released);
          this.#closed.catch(() => {});
        }
        state.settle = null;
        state.reader = null;
        this.#stream = null;
      }
    }

    // Streams §5. A write counts against the high water mark until its
    // promise settles. The sink sees at most one operation at a time.
    const deferred = () => {
      let resolve, reject;
      const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
      promise.catch(() => {});
      return { promise, resolve, reject };
    };
    class WritableStreamDefaultController {
      #abort = new AbortController();
      #fail;
      constructor(fail) { this.#fail = fail; }
      get signal() { return this.#abort.signal; }
      error(reason) { this.#fail(reason); }
      [INTERNAL](reason) { this.#abort.abort(reason); }
    }
    class WritableStream {
      constructor(sink = {}, strategy = {}) {
        if (sink.type !== undefined) throw new RangeError("Unsupported sink type");
        const mark = Number(strategy.highWaterMark ?? 1);
        if (!(mark >= 0)) throw new RangeError("Invalid high water mark");
        const state = this[INTERNAL] = {
          writer: null, size: 0, mark, closed: deferred(), ready: deferred(),
          error: NONE, closing: false, done: false,
        };
        if (mark > 0) state.ready.resolve();
        const fail = reason => {
          if (state.error !== NONE || state.done) return;
          state.error = reason;
          state.closed.reject(reason);
          state.ready.reject(reason);
          state.ready = deferred();
          state.ready.reject(reason);
        };
        const controller = new WritableStreamDefaultController(fail);
        let tail = Promise.resolve(sink.start?.(controller));
        tail.catch(fail);
        const enqueue = operation => {
          tail = tail.then(async () => {
            if (state.error !== NONE) throw state.error;
            await operation();
          });
          tail.catch(fail);
          return tail;
        };
        state.write = chunk => {
          if (state.error !== NONE) return Promise.reject(state.error);
          if (state.closing) return Promise.reject(new TypeError("Stream is closing"));
          let size;
          try {
            size = strategy.size ? Number(strategy.size(chunk)) : 1;
            if (!Number.isFinite(size) || size < 0) throw new RangeError("Invalid chunk size");
          } catch (error) {
            fail(error);
            return Promise.reject(error);
          }
          if (state.size < mark && state.size + size >= mark) state.ready = deferred();
          state.size += size;
          return enqueue(async () => {
            await sink.write?.(chunk, controller);
            state.size -= size;
            if (state.size < mark) state.ready.resolve();
          });
        };
        state.close = () => {
          if (state.error !== NONE) return Promise.reject(state.error);
          if (state.closing) return Promise.reject(new TypeError("Stream is closing"));
          state.closing = true;
          state.ready.resolve();
          return enqueue(async () => {
            await sink.close?.();
            state.done = true;
            state.closed.resolve();
          });
        };
        state.abort = async reason => {
          if (state.done || state.error !== NONE) return;
          controller[INTERNAL](reason);
          fail(reason);
          await tail.catch(() => {});
          await sink.abort?.(reason);
        };
      }
      get locked() { return this[INTERNAL].writer !== null; }
      getWriter() { return new WritableStreamDefaultWriter(this); }
      close() { return this.locked ? Promise.reject(new TypeError("Locked stream")) : this[INTERNAL].close(); }
      abort(reason) { return this.locked ? Promise.reject(new TypeError("Locked stream")) : this[INTERNAL].abort(reason); }
    }
    class WritableStreamDefaultWriter {
      #state;
      constructor(stream) {
        if (!(stream instanceof WritableStream) || stream.locked) throw new TypeError("Expected an unlocked writable stream");
        this.#state = stream[INTERNAL];
        this.#state.writer = this;
      }
      get desiredSize() {
        const s = this.#state;
        if (!s) throw new TypeError("Writer released");
        return s.error !== NONE ? null : s.done ? 0 : s.mark - s.size;
      }
      get ready() { return this.#state?.ready.promise ?? Promise.reject(new TypeError("Writer released")); }
      get closed() { return this.#state?.closed.promise ?? Promise.reject(new TypeError("Writer released")); }
      write(chunk) { return this.#state?.write(chunk) ?? Promise.reject(new TypeError("Writer released")); }
      close() { return this.#state?.close() ?? Promise.reject(new TypeError("Writer released")); }
      abort(reason) { return this.#state?.abort(reason) ?? Promise.reject(new TypeError("Writer released")); }
      releaseLock() {
        if (this.#state) this.#state.writer = this.#state = null;
      }
    }

    // Streams §6: backpressure from the readable side delays the next write.
    class TransformStreamDefaultController {
      #read;
      #write;
      #pressure;
      constructor(read, write, pressure) {
        this.#read = read;
        this.#write = write;
        this.#pressure = pressure;
      }
      get desiredSize() { return this.#read.desiredSize; }
      enqueue(value) {
        this.#read.enqueue(value);
        if (this.desiredSize <= 0) this.#pressure();
      }
      error(reason) { this.#read.error(reason); this.#write.error(reason); this.#pressure(false); }
      terminate() { this.#read.close(); this.#write.error(new TypeError("Transform terminated")); this.#pressure(false); }
    }
    class TransformStream {
      constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
        if (transformer.readableType !== undefined || transformer.writableType !== undefined)
          throw new RangeError("Unsupported transform type");
        let read, controller, pressure = deferred();
        const resume = () => { pressure?.resolve(); pressure = null; };
        this.readable = new ReadableStream({
          start(c) { read = c; },
          pull: resume,
          cancel(reason) { controller.error(reason); return transformer.cancel?.(reason); },
        }, { highWaterMark: 0, ...readableStrategy });
        const run = async operation => {
          try { await operation(); }
          catch (error) { controller.error(error); throw error; }
        };
        this.writable = new WritableStream({
          start(write) {
            controller = new TransformStreamDefaultController(read, write, (block = true) => {
              if (block) pressure ??= deferred();
              else resume();
            });
            write.signal.addEventListener("abort", resume);
            return run(() => transformer.start?.(controller));
          },
          write: chunk => run(async () => {
            if (pressure) await pressure.promise;
            if (transformer.transform) await transformer.transform(chunk, controller);
            else controller.enqueue(chunk);
          }),
          close: () => run(async () => { await transformer.flush?.(controller); read.close(); }),
          abort(reason) { read.error(reason); return transformer.cancel?.(reason); },
        }, writableStrategy);
      }
    }
    // Encoding §7: keep incomplete UTF-8 sequences and surrogate pairs
    // between chunks, flushing the last one when the stream closes.
    class TextDecoderStream {
      constructor(label, options) {
        const decoder = new TextDecoder(label, options);
        const emit = (text, c) => { if (text) c.enqueue(text); };
        const stream = new TransformStream({
          transform(chunk, c) {
            if (binaryOf(chunk) === null) throw new TypeError("Expected a buffer");
            emit(decoder.decode(chunk, { stream: true }), c);
          },
          flush(c) { emit(decoder.decode(), c); },
        });
        Object.assign(this, { readable: stream.readable, writable: stream.writable,
          encoding: decoder.encoding, fatal: decoder.fatal, ignoreBOM: decoder.ignoreBOM });
      }
    }
    class TextEncoderStream {
      constructor() {
        let held = "";
        const encoder = new TextEncoder();
        const stream = new TransformStream({
          transform(value, c) {
            let text = held + String(value);
            held = /[\ud800-\udbff]$/.test(text) ? text.slice(-1) : "";
            if (held) text = text.slice(0, -1);
            if (text) c.enqueue(encoder.encode(text));
          },
          flush(c) { if (held) c.enqueue(encoder.encode("\ufffd")); },
        });
        Object.assign(this, { readable: stream.readable, writable: stream.writable, encoding: encoder.encoding });
      }
    }

    // The bytes of a body, which may still be arriving: the pieces so far,
    // as binary strings, and whoever waits for more. Copies of a body share
    // it, each reading from the start.
    class Source {
      pieces = [];
      closed = false;
      error = NONE;
      #waiting = [];
      constructor(bytes = undefined) {
        if (bytes !== undefined) {
          if (bytes !== "") this.pieces.push(bytes);
          this.closed = true;
        }
      }
      push(piece) {
        this.pieces.push(piece);
        this.#wake();
      }
      close() {
        this.closed = true;
        this.#wake();
      }
      fail(error) {
        if (this.closed || this.error !== NONE) return;
        this.error = error;
        this.#wake();
      }
      #wake() {
        for (const resume of this.#waiting.splice(0)) resume();
      }
      // Resolves when there is something new: a piece after `seen`, the end, or an error.
      more(seen) {
        if (this.pieces.length > seen || this.closed || this.error !== NONE) return Promise.resolve();
        return new Promise((resolve) => this.#waiting.push(resolve));
      }
      // All of it, once it has all arrived.
      async whole() {
        while (!this.closed && this.error === NONE) await this.more(this.pieces.length);
        if (this.error !== NONE) throw this.error;
        return this.pieces.join("");
      }
      // A stream of Uint8Arrays that reads this.
      stream(exclusive = false) {
        let seen = 0;
        return new ReadableStream(
          {
            pull: async (controller) => {
              await this.more(seen);
              if (seen < this.pieces.length) {
                controller.enqueue(fromBinary(this.pieces[seen++]));
                // EventSource owns its response. No clone will need the
                // bytes already consumed on a long-lived connection.
                if (exclusive && seen === this.pieces.length) {
                  this.pieces.length = 0;
                  seen = 0;
                }
              } else if (this.error !== NONE) controller.error(this.error);
              else controller.close();
            },
          },
          { highWaterMark: 0 },
        );
      }
      // The source that a stream of a script's is: its chunks, as they come.
      static of(stream) {
        const source = new Source();
        const reader = stream.getReader();
        const next = () =>
          reader.read().then(({ value, done }) => {
            if (done) return source.close();
            const piece = binaryOf(value);
            if (piece === null) return source.fail(new TypeError("Received non-Uint8Array chunk"));
            source.push(piece);
            return next();
          });
        next().catch((error) => source.fail(error));
        return source;
      }
    }

    // File API §3 and §4.
    class Blob {
      #bytes = "";
      #type = "";
      constructor(parts = [], options = {}) {
        for (const part of parts) {
          if (part instanceof Blob) this.#bytes += part[INTERNAL]();
          else this.#bytes += binaryOf(part) ?? encodeUtf8(part);
        }
        const type = String(options.type ?? "");
        this.#type = /^[\x20-\x7e]*$/.test(type) ? type.toLowerCase() : "";
      }
      get size() {
        return this.#bytes.length;
      }
      get type() {
        return this.#type;
      }
      slice(start = 0, end = this.size, type = "") {
        const copy = new Blob([], { type });
        copy.#bytes = this.#bytes.slice(start, end);
        return copy;
      }
      text() {
        return Promise.resolve(decodeUtf8(this.#bytes));
      }
      arrayBuffer() {
        return Promise.resolve(fromBinary(this.#bytes).buffer);
      }
      bytes() {
        return Promise.resolve(fromBinary(this.#bytes));
      }
      stream() {
        return new Source(this.#bytes).stream();
      }
      [INTERNAL]() {
        return this.#bytes;
      }
      get [Symbol.toStringTag]() {
        return "Blob";
      }
    }
    class File extends Blob {
      #name;
      #lastModified;
      constructor(parts, name, options = {}) {
        if (arguments.length < 2) throw new TypeError("Failed to construct 'File': 2 arguments required.");
        super(parts, options);
        this.#name = String(name);
        this.#lastModified = options.lastModified === undefined ? Date.now() : Number(options.lastModified);
      }
      get name() {
        return this.#name;
      }
      get lastModified() {
        return this.#lastModified;
      }
      get webkitRelativePath() {
        return "";
      }
      get [Symbol.toStringTag]() {
        return "File";
      }
    }

    // XMLHttpRequest §5 Interface FormData.
    class FormData {
      #entries = [];
      constructor(form = undefined, submitter = null) {
        if (form === undefined) return;
        if (!(form instanceof Element) || form.localName !== "form") {
          throw new TypeError("Failed to construct 'FormData': parameter 1 is not of type 'HTMLFormElement'.");
        }
        // The controls that would be sent with the form. Files are not among them yet.
        const entries = JSON.parse(call("formEntries", form[ID], submitter?.[ID] ?? null));
        for (let at = 0; at < entries.length; at += 2) this.#entries.push([entries[at], entries[at + 1]]);
      }
      static #entry(name, value, filename) {
        if (value instanceof Blob && (!(value instanceof File) || filename !== undefined)) {
          value = new File([value], filename ?? (value instanceof File ? value.name : "blob"), { type: value.type });
        }
        return [String(name), value instanceof Blob ? value : String(value)];
      }
      append(name, value, filename = undefined) {
        this.#entries.push(FormData.#entry(name, value, filename));
      }
      set(name, value, filename = undefined) {
        const entry = FormData.#entry(name, value, filename);
        const first = this.#entries.findIndex(([key]) => key === entry[0]);
        if (first < 0) return void this.#entries.push(entry);
        this.#entries = this.#entries.filter(([key], index) => key !== entry[0] || index === first);
        this.#entries[this.#entries.findIndex(([key]) => key === entry[0])] = entry;
      }
      delete(name) {
        this.#entries = this.#entries.filter(([key]) => key !== String(name));
      }
      get(name) {
        return this.#entries.find(([key]) => key === String(name))?.[1] ?? null;
      }
      getAll(name) {
        return this.#entries.filter(([key]) => key === String(name)).map(([, value]) => value);
      }
      has(name) {
        return this.#entries.some(([key]) => key === String(name));
      }
      forEach(callback, thisArg = undefined) {
        for (const [name, value] of this.#entries.slice()) callback.call(thisArg, value, name, this);
      }
      *entries() {
        for (const [name, value] of this.#entries) yield [name, value];
      }
      *keys() {
        for (const [name] of this.#entries) yield name;
      }
      *values() {
        for (const [, value] of this.#entries) yield value;
      }
      [Symbol.iterator]() {
        return this.entries();
      }
      get [Symbol.toStringTag]() {
        return "FormData";
      }
    }
    // HTML §4.10.21.8 Multipart form data.
    const multipart = (form) => {
      let boundary = "----WebKitFormBoundary";
      const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
      for (let count = 0; count < 16; count++) boundary += letters[Math.floor(Math.random() * letters.length)];
      const escape = (name) => encodeUtf8(name.replace(/\r\n|\r|\n/g, "\r\n")).replace(/\n/g, "%0A").replace(/\r/g, "%0D").replace(/"/g, "%22");
      let bytes = "";
      for (const [name, value] of form) {
        bytes += `--${boundary}\r\nContent-Disposition: form-data; name="${escape(name)}"`;
        if (typeof value === "string") bytes += `\r\n\r\n${encodeUtf8(value.replace(/\r\n|\r|\n/g, "\r\n"))}\r\n`;
        else bytes += `; filename="${escape(value.name)}"\r\nContent-Type: ${value.type || "application/octet-stream"}\r\n\r\n${value[INTERNAL]()}\r\n`;
      }
      return { bytes: `${bytes}--${boundary}--\r\n`, type: `multipart/form-data; boundary=${boundary}` };
    };
    // The entries in a body of that type (Fetch §5.3, formData()).
    const parseForm = (bytes, contentType) => {
      const form = new FormData();
      const [essence, ...parameters] = String(contentType ?? "").split(";").map((part) => part.trim());
      if (essence.toLowerCase() === "application/x-www-form-urlencoded") {
        for (const [name, value] of new URLSearchParams(decodeUtf8(bytes))) form.append(name, value);
        return form;
      }
      const boundary = parameters.map((parameter) => /^boundary=("?)(.*)\1$/i.exec(parameter)?.[2]).find(Boolean);
      if (essence.toLowerCase() !== "multipart/form-data" || !boundary) throw new TypeError("Failed to fetch");
      const parts = `\r\n${bytes}`.split(`\r\n--${boundary}`);
      if (parts.length < 2 || !parts[parts.length - 1].startsWith("--")) throw new TypeError("Failed to fetch");
      for (const part of parts.slice(1, -1)) {
        const split = part.indexOf("\r\n\r\n");
        if (split < 0) throw new TypeError("Failed to fetch");
        const head = decodeUtf8(part.slice(0, split));
        const content = part.slice(split + 4);
        const unquote = (text) => text?.replace(/%0A/g, "\n").replace(/%0D/g, "\r").replace(/%22/g, '"');
        const name = unquote(/content-disposition:[^\r\n]*?[; ]name="([^"]*)"/i.exec(head)?.[1]);
        if (name === undefined) throw new TypeError("Failed to fetch");
        const filename = unquote(/content-disposition:[^\r\n]*?[; ]filename="([^"]*)"/i.exec(head)?.[1]);
        if (filename === undefined) {
          form.append(name, decodeUtf8(content));
        } else {
          const type = /content-type:[ \t]*([^\r\n]*)/i.exec(head)?.[1].trim() ?? "text/plain";
          form.append(name, new File([fromBinary(content)], filename, { type }));
        }
      }
      return form;
    };

    // What is a body already: of a response that is arriving, of a copy.
    class Raw {
      constructor(source) {
        this.source = source;
      }
    }
    // Fetch §5.3: what a script can give as a body, as the bytes to send and
    // the Content-Type it implies.
    const extractBody = (body) => {
      const whole = (bytes, type) => ({ source: new Source(bytes), type });
      if (body == null) return { source: null, type: null };
      if (body instanceof Raw) return { source: body.source, type: null };
      if (body instanceof ReadableStream) {
        if (body.locked || body[INTERNAL].disturbed) throw new TypeError("ReadableStream is locked or disturbed");
        return { source: Source.of(body), type: null };
      }
      if (body instanceof Blob) return whole(body[INTERNAL](), body.type || null);
      if (body instanceof FormData) {
        const { bytes, type } = multipart(body);
        return whole(bytes, type);
      }
      if (body instanceof URLSearchParams) return whole(encodeUtf8(String(body)), "application/x-www-form-urlencoded;charset=UTF-8");
      const binary = binaryOf(body);
      if (binary !== null) return whole(binary, null);
      return whole(encodeUtf8(body), "text/plain;charset=UTF-8");
    };

    // Fetch §5.3 "Body mixin". The body is a `Source` of bytes, or null.
    class Body {
      #source;
      #used = false;
      #stream = null;
      constructor(source) {
        this.#source = source;
      }
      get body() {
        if (this.#source === null) return null;
        return (this.#stream ??= this.#source.stream());
      }
      get bodyUsed() {
        return this.#used || Boolean(this.#stream?.[INTERNAL].disturbed);
      }
      // The bytes, once. Rejects like Chromium when they were read before.
      #consume() {
        if (this.bodyUsed || this.#stream?.locked) return Promise.reject(new TypeError("body stream already read"));
        if (this.#source === null) return Promise.resolve("");
        this.#used = true;
        return this.#source.whole();
      }
      text() {
        return this.#consume().then(decodeUtf8);
      }
      json() {
        return this.#consume().then(decodeUtf8).then(JSON.parse);
      }
      arrayBuffer() {
        return this.#consume().then((bytes) => fromBinary(bytes).buffer);
      }
      bytes() {
        return this.#consume().then(fromBinary);
      }
      blob() {
        return this.#consume().then((bytes) => new Blob([fromBinary(bytes)], { type: this.headers.get("content-type") ?? "" }));
      }
      formData() {
        return this.#consume().then((bytes) => parseForm(bytes, this.headers.get("content-type")));
      }
      // Hands the body over: to the engine to send it, or to a copy.
      [INTERNAL](keep = false) {
        if (this.bodyUsed || this.#stream?.locked) throw new TypeError("Cannot construct a Request with a Request object that has already been used.");
        if (!keep) this.#used = this.#source !== null;
        return this.#source;
      }
    }

    // Fetch §5.1, the "request-no-cors" guard: the headers a request to
    // another origin may carry without that origin's consent.
    const isSimpleHeader = (name, value) =>
      ["accept", "accept-language", "content-language"].includes(name) ||
      (name === "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].includes(value.split(";")[0].trim().toLowerCase()));

    const METHODS = ["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT"];

    // Fetch §5.4
    class Request extends Body {
      #url;
      #method;
      #headers;
      #mode;
      #credentials;
      #signal;
      #redirect;
      constructor(input, init = {}) {
        const from = input instanceof Request ? input : null;
        const redirect = init.redirect !== undefined ? String(init.redirect) : (from?.redirect ?? "follow");
        if (!["follow", "error", "manual"].includes(redirect)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${redirect}' is not a valid enum value of type RequestRedirect.`);
        }
        let method = init.method !== undefined ? String(init.method) : (from?.method ?? "GET");
        if (!TOKEN.test(method) || /^(connect|trace|track)$/i.test(method)) {
          throw new TypeError(`'${method}' HTTP method is unsupported.`);
        }
        if (METHODS.includes(method.toUpperCase())) method = method.toUpperCase();
        const mode = init.mode !== undefined ? String(init.mode) : (from?.mode ?? "cors");
        if (!["cors", "no-cors", "same-origin"].includes(mode)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${mode}' is not a valid enum value of type RequestMode.`);
        }
        if (mode === "no-cors" && !["GET", "HEAD", "POST"].includes(method)) {
          throw new TypeError(`'${method}' is unsupported in no-cors mode.`);
        }
        const credentials = init.credentials !== undefined ? String(init.credentials) : (from?.credentials ?? "same-origin");
        if (!["omit", "same-origin", "include"].includes(credentials)) {
          throw new TypeError(`Failed to construct 'Request': The provided value '${credentials}' is not a valid enum value of type RequestCredentials.`);
        }
        const headers = new Headers(init.headers !== undefined ? init.headers : from?.headers);
        if (mode === "no-cors") {
          for (const [name, value] of [...headers]) if (!isSimpleHeader(name, value)) headers.delete(name);
        }
        if (init.body instanceof ReadableStream && init.duplex !== "half") {
          throw new TypeError("Failed to construct 'Request': The `duplex` member must be specified for a request with a streaming body");
        }
        const { source: text, type } = init.body != null ? extractBody(init.body) : { source: from ? from[INTERNAL]() : null, type: null };
        if (text !== null && (method === "GET" || method === "HEAD")) {
          throw new TypeError("Request with GET/HEAD method cannot have body.");
        }
        if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
        const signal = init.signal !== undefined ? init.signal : (from?.signal ?? null);
        if (signal !== null && !(signal instanceof AbortSignal)) {
          throw new TypeError("Failed to construct 'Request': member signal is not of type AbortSignal.");
        }
        let url;
        try {
          url = from ? from.url : call("resolve", String(input));
        } catch {
          throw new TypeError(`Failed to parse URL from ${input}`);
        }
        super(text);
        this.#url = url;
        this.#method = method;
        this.#headers = headers;
        this.#mode = mode;
        this.#credentials = credentials;
        this.#redirect = redirect;
        // A request always has a signal of its own, which follows the given one.
        this.#signal = new AbortSignal(INTERNAL);
        if (signal?.aborted) this.#signal[INTERNAL](signal.reason);
        else signal?.addEventListener("abort", () => this.#signal[INTERNAL](signal.reason));
      }
      get url() {
        return this.#url;
      }
      get method() {
        return this.#method;
      }
      get headers() {
        return this.#headers;
      }
      get mode() {
        return this.#mode;
      }
      get credentials() {
        return this.#credentials;
      }
      get signal() {
        return this.#signal;
      }
      get redirect() {
        return this.#redirect;
      }
      get cache() {
        return "default";
      }
      clone() {
        const copy = new Request(this.#url, { method: this.#method, headers: this.#headers, mode: this.#mode, credentials: this.#credentials, redirect: this.#redirect, signal: this.#signal });
        return this[INTERNAL](true) === null ? copy : new Request(copy, { body: new Raw(this[INTERNAL](true)) });
      }
    }

    // Fetch §5.5
    class Response extends Body {
      #type = "default";
      #url = "";
      #redirected = false;
      #status;
      #statusText;
      #headers;
      constructor(body = null, init = {}) {
        const internal = init[INTERNAL];
        const status = init.status !== undefined ? Number(init.status) : 200;
        if (!internal && !(status >= 200 && status <= 599)) {
          throw new RangeError(`Failed to construct 'Response': The status provided (${status}) is outside the range [200, 599].`);
        }
        const statusText = init.statusText !== undefined ? String(init.statusText) : "";
        const headers = new Headers(init.headers);
        const { source: text, type } = extractBody(body);
        if (text !== null && !init[INTERNAL] && [101, 103, 204, 205, 304].includes(status)) {
          throw new TypeError("Failed to construct 'Response': Response with null body status cannot have body");
        }
        if (type !== null && !headers.has("content-type")) headers.set("content-type", type);
        super(text);
        this.#status = status;
        this.#statusText = statusText;
        this.#headers = headers;
        if (internal) {
          this.#type = internal.type;
          this.#url = internal.url;
          this.#redirected = internal.redirected ?? false;
          immutable.add(headers);
        }
      }
      get type() {
        return this.#type;
      }
      get url() {
        return this.#url;
      }
      get redirected() {
        return this.#redirected;
      }
      get status() {
        return this.#status;
      }
      get ok() {
        return this.#status >= 200 && this.#status <= 299;
      }
      get statusText() {
        return this.#statusText;
      }
      get headers() {
        return this.#headers;
      }
      clone() {
        const init = { status: this.#status, statusText: this.#statusText, headers: this.#headers };
        init[INTERNAL] = { type: this.#type, url: this.#url, redirected: this.#redirected };
        const source = this[INTERNAL](true);
        return new Response(source === null ? null : new Raw(source), init);
      }
      static error() {
        const init = { status: 0 };
        init[INTERNAL] = { type: "error", url: "" };
        return new Response(null, init);
      }
      static json(data, init = {}) {
        const headers = new Headers(init.headers);
        if (!headers.has("content-type")) headers.set("content-type", "application/json");
        return new Response(JSON.stringify(data), { ...init, headers });
      }
    }

    // The requests that are under way, by the number the engine knows them by.
    const pending = new Map();
    let lastRequest = 0;

    // Fetch §5.6
    const fetch = (input, init = undefined) =>
      new Promise((resolve, reject) => {
        let request;
        try {
          request = new Request(input, init);
        } catch (error) {
          if (error instanceof TypeError) error.message = `Failed to execute 'fetch' on 'Window': ${error.message}`;
          throw error;
        }
        const signal = request.signal;
        if (signal.aborted) return reject(signal.reason);
        const id = ++lastRequest;
        pending.set(id, { resolve, reject });
        const headers = [...request.headers].map(([name, value]) => `${name}: ${value}\n`).join("");
        // A body that is a stream is sent once it has all been written.
        const source = request[INTERNAL]();
        const send = (bytes) => {
          if (pending.has(id)) call("fetch", id, request.method, request.url, headers, bytes, request.mode, request.credentials, request.redirect);
        };
        if (source === null) send(null);
        else if (source.closed) send(source.pieces.join(""));
        else source.whole().then(send, (error) => pending.delete(id) && reject(error));
        signal.addEventListener("abort", () => {
          // Before the response has begun the promise is rejected; after
          // that, the body breaks off.
          const waiting = pending.delete(id);
          const body = arriving.get(id);
          if (!waiting && !body) return;
          arriving.delete(id);
          call("abortFetch", id);
          if (waiting) reject(signal.reason);
          body?.fail(signal.reason);
        });
      });

    // HTML §9.2: parse an event stream as it arrives. A blank line
    // commits the ID even when there is no message to dispatch.
    class EventSource extends EventTarget {
      #url;
      #credentials;
      #state = 0;
      #retry = 3000;
      #last = "";
      #request;
      #timer;
      constructor(url, options = {}) {
        super();
        try { this.#url = new URL(url, locationObject.href).href; }
        catch { throw new DOMException("Invalid event source URL", "SyntaxError"); }
        this.#credentials = Boolean(options.withCredentials);
        this.#connect();
      }
      get url() { return this.#url; }
      get readyState() { return this.#state; }
      get withCredentials() { return this.#credentials; }
      close() {
        this.#state = 2;
        clearTimeout(this.#timer);
        this.#request?.abort();
      }
      async #connect() {
        this.#request = new AbortController();
        const headers = { Accept: "text/event-stream" };
        if (this.#last) headers["Last-Event-ID"] = this.#last;
        try {
          const response = await fetch(this.#url, {
            headers, signal: this.#request.signal, credentials: this.#credentials ? "include" : "same-origin",
          });
          if (this.#state === 2) return;
          const mime = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
          if (response.status !== 200 || mime !== "text/event-stream") {
            this.close();
            this.dispatchEvent(new Event("error"));
            return;
          }
          this.#state = 1;
          this.dispatchEvent(new Event("open"));
          if (this.#state === 2) return;
          const origin = new URL(response.url).origin;
          let id = this.#last, type = "", data = "", pending = "", cr = false;
          const line = text => {
            if (!text) {
              this.#last = id;
              if (data) this.dispatchEvent(new (interfaceOf("MessageEvent"))(type || "message", {
                data: data.slice(0, -1), origin, lastEventId: id,
              }));
              data = type = "";
              return;
            }
            const colon = text.indexOf(":");
            const field = colon < 0 ? text : text.slice(0, colon);
            const value = colon < 0 ? "" : text.slice(colon + 1).replace(/^ /, "");
            if (field === "data") data += value + "\n";
            else if (field === "event") type = value;
            else if (field === "id" && !value.includes("\0")) id = value;
            else if (field === "retry" && /^\d+$/.test(value)) this.#retry = Math.min(Number(value), 2147483647);
          };
          const bytes = response[INTERNAL]().stream(true);
          for await (const chunk of bytes.pipeThrough(new TextDecoderStream())) {
            for (const c of chunk) {
              if (this.#state === 2) return;
              if (c === "\r" || c === "\n") {
                if (!cr || c !== "\n") line(pending);
                pending = "";
              } else pending += c;
              cr = c === "\r";
            }
          }
        } catch {
          // Fetch failures and interrupted responses reconnect just like EOF.
        }
        if (this.#state === 2) return;
        this.#state = 0;
        this.dispatchEvent(new Event("error"));
        if (this.#state !== 2) this.#timer = setTimeout(() => this.#connect(), this.#retry);
      }
    }
    for (const target of [EventSource, EventSource.prototype]) {
      Object.assign(target, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
    }
    for (const type of ["open", "message"]) {
      Object.defineProperty(EventSource.prototype, "on" + type, {
        configurable: true,
        get() { return currentHandler(this, type); },
        set(value) { handlerSlot(this, type, false).handler = typeof value === "function" ? value : null; },
      });
    }

    // The engine reports the outcome of a request.
    // The bodies of responses that are still arriving, by the same number.
    const arriving = new Map();
    const fetched = (id, type, status, statusText, url, headerLines, redirected) => {
      const request = pending.get(id);
      if (!pending.delete(id)) return;
      if (type === "error") return request.reject(new TypeError("Failed to fetch"));
      const headers = headerLines
        .split("\n")
        .filter((line) => line !== "")
        .map((line) => [line.slice(0, line.indexOf(": ")), line.slice(line.indexOf(": ") + 2)]);
      const init = { status, statusText, headers };
      init[INTERNAL] = { type, url, redirected };
      // Like Chromium, a response from the network has a body to read even
      // when its status says there is none. What scripts may not see has not.
      if (type === "opaque" || type === "opaqueredirect") return request.resolve(new Response(null, init));
      const body = new Source();
      arriving.set(id, body);
      request.resolve(new Response(new Raw(body), init));
    };
    // More of the body of a response has arrived; the body has ended, or
    // has broken off.
    const fetchedBody = (id, piece) => arriving.get(id)?.push(piece);
    const fetchedEnd = (id, failed) => {
      const body = arriving.get(id);
      arriving.delete(id);
      if (failed) body?.fail(new TypeError("network error"));
      else body?.close();
    };

    // ---- XMLHttpRequest (XMLHttpRequest Standard) ----
    //
    // On top of fetch: the same requests, with another way of telling how
    // they go. Not here: synchronous requests (the engine never waits), and
    // responses as documents (`responseXML`, `responseType = "document"`).
    const XHR_EVENTS = ["readystatechange", "loadstart", "progress", "abort", "error", "load", "timeout", "loadend"];
    class XMLHttpRequestEventTarget extends EventTarget {}
    for (const type of XHR_EVENTS) {
      const slot = Symbol(type);
      Object.defineProperty(XMLHttpRequestEventTarget.prototype, `on${type}`, {
        configurable: true,
        enumerable: true,
        get() {
          return this[slot]?.handler ?? null;
        },
        set(handler) {
          if (!this[slot]) {
            const held = (this[slot] = { handler: null });
            this.addEventListener(type, (event) => held.handler?.call(this, event));
          }
          this[slot].handler = typeof handler === "function" ? handler : null;
        },
      });
    }
    class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
    class XMLHttpRequest extends XMLHttpRequestEventTarget {
      #state = 0;
      #method = "GET";
      #url = "";
      #headers = new Headers();
      #sending = false;
      #controller = null;
      #response = null;
      #received = "";
      #failed = false;
      #type = "";
      #timeout = 0;
      #timer = null;
      #credentials = false;
      #mime = null;
      #upload = new XMLHttpRequestUpload();
      #run = 0;
      get readyState() {
        return this.#state;
      }
      get upload() {
        return this.#upload;
      }
      get status() {
        return this.#response?.status ?? 0;
      }
      get statusText() {
        return this.#response?.statusText ?? "";
      }
      get responseURL() {
        return this.#response?.url ?? "";
      }
      get withCredentials() {
        return this.#credentials;
      }
      set withCredentials(value) {
        if (this.#state > 1 || this.#sending) throw new DOMException("Failed to set the 'withCredentials' property on 'XMLHttpRequest': The value may only be set if the object's state is UNSENT or OPENED.", "InvalidStateError");
        this.#credentials = Boolean(value);
      }
      get timeout() {
        return this.#timeout;
      }
      set timeout(value) {
        this.#timeout = Math.max(0, Number(value) || 0);
      }
      get responseType() {
        return this.#type;
      }
      set responseType(value) {
        if (this.#state >= 3) throw new DOMException("Failed to set the 'responseType' property on 'XMLHttpRequest': The response type cannot be set if the object's state is LOADING or DONE.", "InvalidStateError");
        if (["", "text", "json", "arraybuffer", "blob"].includes(value)) this.#type = value;
        else if (value === "document") console.warn("XMLHttpRequest: the response type \"document\" is not supported");
      }
      get responseText() {
        if (this.#type !== "" && this.#type !== "text") {
          throw new DOMException(`Failed to read the 'responseText' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'text' (was '${this.#type}').`, "InvalidStateError");
        }
        return this.#state < 3 || this.#failed ? "" : decodeUtf8(this.#received);
      }
      get responseXML() {
        if (this.#type !== "") throw new DOMException("Failed to read the 'responseXML' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'document'.", "InvalidStateError");
        return null;
      }
      get response() {
        if (this.#type === "" || this.#type === "text") return this.responseText;
        if (this.#state !== 4 || this.#failed) return null;
        if (this.#type === "arraybuffer") return fromBinary(this.#received).buffer;
        if (this.#type === "blob") return new Blob([fromBinary(this.#received)], { type: this.#mime ?? this.#response?.headers.get("content-type") ?? "" });
        try {
          return JSON.parse(decodeUtf8(this.#received));
        } catch {
          return null;
        }
      }
      open(method, url, async = true) {
        method = String(method);
        if (!TOKEN.test(method)) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' is not a valid HTTP method.`, "SyntaxError");
        if (["CONNECT", "TRACE", "TRACK"].includes(method.toUpperCase())) throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': '${method}' HTTP method is unsupported.`, "SecurityError");
        let target;
        try {
          target = call("resolve", String(url));
        } catch {
          throw new DOMException(`Failed to execute 'open' on 'XMLHttpRequest': Invalid URL`, "SyntaxError");
        }
        if (!async) throw new DOMException("Failed to execute 'open' on 'XMLHttpRequest': Synchronous requests are not supported.", "NotSupportedError");
        this.#stop();
        this.#method = METHODS.includes(method.toUpperCase()) ? method.toUpperCase() : method;
        this.#url = target;
        this.#headers = new Headers();
        this.#response = null;
        this.#received = "";
        this.#failed = false;
        this.#sending = false;
        if (this.#state !== 1) this.#change(1);
      }
      setRequestHeader(name, value) {
        if (this.#state !== 1 || this.#sending) throw new DOMException("Failed to execute 'setRequestHeader' on 'XMLHttpRequest': The object's state must be OPENED.", "InvalidStateError");
        try {
          this.#headers.append(name, value);
        } catch {
          throw new DOMException(`Failed to execute 'setRequestHeader' on 'XMLHttpRequest': '${name}' is not a valid HTTP header field name or value.`, "SyntaxError");
        }
      }
      overrideMimeType(mime) {
        if (this.#state >= 3) throw new DOMException("Failed to execute 'overrideMimeType' on 'XMLHttpRequest': MimeType cannot be overridden when the state is LOADING or DONE.", "InvalidStateError");
        this.#mime = String(mime);
      }
      getResponseHeader(name) {
        if (this.#state < 2 || this.#failed) return null;
        try {
          return this.#response?.headers.get(name) ?? null;
        } catch {
          return null;
        }
      }
      getAllResponseHeaders() {
        if (this.#state < 2 || this.#failed || !this.#response) return "";
        return [...this.#response.headers].map(([name, value]) => `${name}: ${value}\r\n`).join("");
      }
      #change(state) {
        this.#state = state;
        this.dispatchEvent(new Event("readystatechange"));
      }
      #progress(target, type, loaded = 0, total = 0, lengthComputable = false) {
        target.dispatchEvent(new (interfaceOf("ProgressEvent"))(type, { loaded, total, lengthComputable }));
      }
      // Gives up what is under way, without telling anybody.
      #stop() {
        this.#run++;
        clearTimeout(this.#timer);
        this.#controller?.abort();
        this.#controller = null;
      }
      // The request has ended badly: with "error", "abort" or "timeout".
      #fail(type) {
        this.#stop();
        this.#failed = true;
        this.#response = null;
        this.#received = "";
        this.#sending = false;
        this.#change(4);
        this.#progress(this, type);
        this.#progress(this, "loadend");
      }
      send(body = null) {
        if (this.#state !== 1 || this.#sending) throw new DOMException("Failed to execute 'send' on 'XMLHttpRequest': The object's state must be OPENED.", "InvalidStateError");
        const hasBody = body !== null && body !== undefined && this.#method !== "GET" && this.#method !== "HEAD";
        const run = ++this.#run;
        const controller = (this.#controller = new AbortController());
        this.#sending = true;
        let request;
        try {
          request = new Request(this.#url, {
            method: this.#method,
            headers: this.#headers,
            body: hasBody ? body : undefined,
            credentials: this.#credentials ? "include" : "same-origin",
            signal: controller.signal,
          });
        } catch (error) {
          this.#sending = false;
          throw error;
        }
        this.#progress(this, "loadstart");
        if (run !== this.#run) return;
        if (hasBody) {
          // When the body has been sent is not known here: the upload is
          // told that it went as soon as it is on its way.
          const size = request[INTERNAL](true)?.pieces.join("").length ?? 0;
          for (const type of ["loadstart", "progress", "load", "loadend"]) this.#progress(this.#upload, type, type === "loadstart" ? 0 : size, size, true);
          if (run !== this.#run) return;
        }
        if (this.#timeout > 0) this.#timer = setTimeout(() => run === this.#run && this.#fail("timeout"), this.#timeout);
        fetch(request).then(
          async (response) => {
            if (run !== this.#run) return;
            this.#response = response;
            this.#change(2);
            const source = response[INTERNAL](true);
            const length = Number(response.headers.get("content-length"));
            const known = response.headers.has("content-length") && !response.headers.has("content-encoding") && Number.isFinite(length);
            let seen = 0;
            while (source !== null && run === this.#run) {
              await source.more(seen);
              if (run !== this.#run) return;
              if (source.error !== NONE) return this.#fail("error");
              if (seen === source.pieces.length) break;
              this.#received += source.pieces.slice(seen).join("");
              seen = source.pieces.length;
              if (this.#state !== 3) this.#state = 3;
              this.dispatchEvent(new Event("readystatechange"));
              if (run !== this.#run) return;
              this.#progress(this, "progress", this.#received.length, known ? length : 0, known);
            }
            if (run !== this.#run) return;
            clearTimeout(this.#timer);
            this.#sending = false;
            this.#controller = null;
            // Like Chromium, a response without a body has no length to tell.
            const computable = known && this.#received.length > 0;
            const [loaded, total] = [this.#received.length, computable ? length : 0];
            this.#change(4);
            this.#progress(this, "load", loaded, total, computable);
            this.#progress(this, "loadend", loaded, total, computable);
          },
          () => run === this.#run && this.#fail("error"),
        );
      }
      abort() {
        const active = this.#sending || this.#state === 2 || this.#state === 3;
        if (active) this.#fail("abort");
        else this.#stop();
        // Without an event: the object is as good as new.
        if (this.#state === 4) this.#state = 0;
      }
    }
    for (const [name, value] of Object.entries({ UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 })) {
      for (const target of [XMLHttpRequest, XMLHttpRequest.prototype]) Object.defineProperty(target, name, { value, enumerable: true });
    }

    return { XMLHttpRequest, XMLHttpRequestUpload, XMLHttpRequestEventTarget, Headers, Request, Response, AbortController, AbortSignal, TextEncoder, TextDecoder, Blob, File, FormData, ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultController, WritableStreamDefaultWriter, TransformStream, TransformStreamDefaultController, TextEncoderStream, TextDecoderStream, EventSource, fetch, fetched, fetchedBody, fetchedEnd };
})
