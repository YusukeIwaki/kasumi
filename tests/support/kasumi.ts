// Launches the kasumi binary and connects a BiDi client to it.

import { resolve } from "node:path";
import { BidiClient } from "./bidi";

/** The kasumi binary under test. */
export const BINARY = process.env.KASUMI_BIN ?? resolve(import.meta.dir, "../../target/debug/kasumi");

export interface Kasumi {
  pid: number;
  bidi: BidiClient;
  /** Resolves with the exit code once the process has ended. */
  exited: Promise<number>;
  /**
   * Resolves with the first line kasumi has written to standard error that
   * matches, including earlier ones. Rejects if none comes in time.
   */
  waitForStderr(pattern: RegExp): Promise<string>;
  /** The lines written to standard error so far. */
  stderrLines(): string[];
  close(): Promise<void>;
}

/**
 * Starts kasumi on a free port and returns a connected client without a session.
 * `env` is added to the environment of the process.
 */
export async function launch(env: Record<string, string> = {}, binary = BINARY): Promise<Kasumi> {
  const child = Bun.spawn([binary, "--port", "0"], {
    stdout: "pipe",
    stderr: "pipe",
    env: { ...process.env, ...env },
  });
  const lines: string[] = [];
  const waiters: { pattern: RegExp; resolve(line: string): void }[] = [];
  void (async () => {
    const decoder = new TextDecoder();
    let partial = "";
    for await (const chunk of child.stderr) {
      // Still shown, as when the process wrote to the terminal itself.
      process.stderr.write(chunk);
      partial += decoder.decode(chunk, { stream: true });
      const complete = partial.split("\n");
      partial = complete.pop()!;
      for (const line of complete) {
        lines.push(line);
        for (const waiter of waiters.splice(0)) {
          if (waiter.pattern.test(line)) waiter.resolve(line);
          else waiters.push(waiter);
        }
      }
    }
  })();
  const endpoint = await readEndpoint(child.stdout);
  const bidi = await BidiClient.connect(endpoint);
  return {
    pid: child.pid,
    bidi,
    exited: child.exited,
    stderrLines: () => [...lines],
    waitForStderr(pattern) {
      const seen = lines.find((line) => pattern.test(line));
      if (seen !== undefined) return Promise.resolve(seen);
      return new Promise((resolve, reject) => {
        const timer = setTimeout(
          () => reject(new Error(`kasumi wrote nothing matching ${pattern} to standard error`)),
          2000,
        );
        waiters.push({
          pattern,
          resolve(line) {
            clearTimeout(timer);
            resolve(line);
          },
        });
      });
    },
    async close() {
      bidi.close();
      child.kill();
      await child.exited;
    },
  };
}

/** Starts kasumi and opens a BiDi session with the given capabilities. */
export async function launchWithSession(
  capabilities: Record<string, unknown> = {},
  env: Record<string, string> = {},
): Promise<Kasumi> {
  const kasumi = await launch(env);
  await kasumi.bidi.send("session.new", { capabilities: { alwaysMatch: capabilities } });
  return kasumi;
}

async function readEndpoint(stdout: ReadableStream<Uint8Array>): Promise<string> {
  const decoder = new TextDecoder();
  let output = "";
  for await (const chunk of stdout) {
    output += decoder.decode(chunk, { stream: true });
    const match = output.match(/BiDi listening on (ws:\/\/\S+)/);
    if (match) return match[1]!;
  }
  throw new Error(`kasumi exited before printing its endpoint. Output: ${output}`);
}
