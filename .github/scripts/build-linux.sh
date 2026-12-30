#!/bin/sh
# Builds the release binary for one C library. Runs inside a container of the
# oldest distribution release the binary is meant for, with the repository as
# the working directory, and leaves the binary at dist/kasumi.
#
# usage: build-linux.sh <gnu|musl>
set -eu

case "$1" in
  gnu)
    apt-get update
    apt-get install -y --no-install-recommends \
      ca-certificates curl gcc libc6-dev pkg-config libjavascriptcoregtk-4.1-dev libssl-dev
    ;;
  musl)
    apk add --no-cache build-base curl pkgconf webkit2gtk-4.1-dev openssl-dev
    # Rust links musl statically unless told otherwise, and a static binary
    # cannot load the system's JavaScriptCore and OpenSSL.
    export RUSTFLAGS="-C target-feature=-crt-static"
    ;;
  *)
    echo "usage: build-linux.sh <gnu|musl>" >&2
    exit 2
    ;;
esac

curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
. "$HOME/.cargo/env"

# Outside the mounted repository, so that nothing owned by root is left in it.
cargo build --release --locked --target-dir /tmp/target
mkdir -p dist
cp /tmp/target/release/kasumi dist/kasumi
