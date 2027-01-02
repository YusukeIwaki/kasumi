#!/bin/sh
# Signs kasumi binaries so that JavaScriptCore compiles scripts on macOS.
#
# The system JavaScriptCore.framework turns its JIT on only in a process that
# has the com.apple.security.cs.allow-jit entitlement. The signature the linker
# puts on a binary has none, so a binary straight out of `cargo build` runs
# every script in the interpreter, some 50 times slower on a plain loop. This
# replaces that signature with an ad-hoc one (no certificate) that carries
# crates/kasumi/macos.entitlements. See docs/profiling_notes.md, "macOS の JIT".
#
# Does nothing on other systems, and nothing to a binary already signed so.
# Cargo signs anew whenever it links, so run this after each build.
#
# usage: sign-macos.sh <binary>...
set -eu

[ "$(uname -s)" = Darwin ] || exit 0
entitlements="$(dirname "$0")/../crates/kasumi/macos.entitlements"

for binary; do
  if codesign --display --entitlements - "$binary" 2> /dev/null | grep -q com.apple.security.cs.allow-jit; then
    continue
  fi
  # codesign reports "replacing existing signature" on success.
  if ! output=$(codesign --sign - --force --entitlements "$entitlements" "$binary" 2>&1); then
    echo "$output" >&2
    exit 1
  fi
done
