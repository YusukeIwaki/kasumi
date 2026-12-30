// Launches the kasumi binary and connects a BiDi client to it.

import { resolve } from "node:path";
import { BidiClient } from "./bidi";

const BINARY = process.env.KASUMI_BIN ?? resolve(import.meta.dir, "../../target/debug/kasumi");

export interface Kasumi {
  bidi: BidiClient;
  /** Resolves with the exit code once the process has ended. */
  exited: Promise<number>;
  close(): Promise<void>;
}

/**
 * Starts kasumi on a free port and returns a connected client without a session.
 * `env` is added to the environment of the process.
 */
export async function launch(env: Record<string, string> = {}): Promise<Kasumi> {
  const child = Bun.spawn([BINARY, "--port", "0"], {
    stdout: "pipe",
    stderr: "inherit",
    env: { ...process.env, ...env },
  });
  const endpoint = await readEndpoint(child.stdout);
  const bidi = await BidiClient.connect(endpoint);
  return {
    bidi,
    exited: child.exited,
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
