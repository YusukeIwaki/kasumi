// Tests that read the lines kasumi writes to standard error under
// KASUMI_STYLE_TRACE (`style ...`, `layout lookups ...`). Only a measuring
// build writes them: a debug build, or
// one with the `style-trace` feature of kasumi-engine. The binaries that are
// released do not, and the nightly workflow runs the tests against those.
//
// Whoever runs the tests against a binary that does not trace says so with
// KASUMI_NO_TRACE=1. The tests written with `traceTest` are then skipped, and
// Bun counts them as "skip". Nothing is detected: without the variable every
// test runs, so a build that stops tracing fails them instead of hiding them.
// tests/bidi/trace_build.test.ts checks that what was said is true.

import { test } from "bun:test";
import { type Kasumi, launchWithSession } from "./kasumi";

/**
 * Whether the binary under test is expected to write the trace. For a test of
 * what a page sees that also checks a count in passing: `if (TRACES) expect(...)`.
 */
export const TRACES = process.env.KASUMI_NO_TRACE !== "1";

/** `test`, for a test that needs the trace. Skipped when the binary has none. */
export const traceTest = test.skipIf(!TRACES);

/**
 * Starts kasumi with a session and the trace in the given mode. `env` is
 * added to the environment (KASUMI_STYLE_CHECK, which only a measuring build
 * reads too).
 */
export function launchTraced(mode = "on", env: Record<string, string> = {}): Promise<Kasumi> {
  return launchWithSession({}, { ...env, KASUMI_STYLE_TRACE: mode });
}
