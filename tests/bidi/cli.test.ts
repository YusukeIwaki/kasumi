// The command line of the kasumi binary, apart from serving BiDi.

import { expect, test } from "bun:test";
import { BINARY } from "../support/kasumi";

function run(...args: string[]) {
  const { exitCode, stdout, stderr } = Bun.spawnSync([BINARY, ...args]);
  return { exitCode, stdout: stdout.toString(), stderr: stderr.toString() };
}

test("--version prints the version, and the commit of a published build", () => {
  const { exitCode, stdout } = run("--version");
  expect(exitCode).toBe(0);
  expect(stdout).toMatch(/^kasumi \d+\.\d+\.\d+( \([0-9a-f]{40}\))?\n$/);
});

test("an unknown option prints the usage and fails", () => {
  const { exitCode, stdout, stderr } = run("--verbose");
  expect(exitCode).toBe(2);
  expect(stdout).toBe("");
  expect(stderr).toStartWith("usage: kasumi ");
});
