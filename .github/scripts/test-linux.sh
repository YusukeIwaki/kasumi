#!/bin/sh
# Checks dist/kasumi on the distributions it is released for. Runs on the
# host, from the root of the repository, after `bun install`.
#
# 1. On clean images, the packages docs/install.md names are enough to start it.
# 2. The whole test suite passes against it, inside a container. The log also
#    says whether JavaScriptCore compiles scripts there (tools/jit-check.ts).
#    A release build does not write the style trace: the tests that read it
#    are skipped, and Bun counts them (tests/support/trace.ts).
#
# usage: test-linux.sh <gnu|musl>
set -eu

case "$1" in
  gnu)
    images="debian:bookworm-slim debian:trixie-slim"
    install="apt-get update -qq && apt-get install -y -qq --no-install-recommends libjavascriptcoregtk-4.1-0 ca-certificates"
    # ca-certificates brings the openssl command the tests need.
    test_image="oven/bun:debian"
    test_install="$install"
    ;;
  musl)
    images="alpine:3.22 alpine:latest"
    install="apk add --no-cache -q webkit2gtk-4.1"
    test_image="oven/bun:alpine"
    test_install="$install openssl"
    ;;
  *)
    echo "usage: test-linux.sh <gnu|musl>" >&2
    exit 2
    ;;
esac

for image in $images; do
  echo "::group::start on $image"
  docker run --rm -v "$PWD/dist:/dist:ro" --entrypoint sh "$image" -euc "
    $install
    /dist/kasumi --version
    /dist/kasumi --port 0 > /tmp/stdout &
    sleep 2
    cat /tmp/stdout
    grep -q 'BiDi listening' /tmp/stdout
  "
  echo "::endgroup::"
done

docker run --rm -v "$PWD:/src" -w /src -e KASUMI_BIN=/src/dist/kasumi -e KASUMI_NO_TRACE=1 --entrypoint sh "$test_image" -euc "
  $test_install
  bun tools/jit-check.ts
  bun test
"
