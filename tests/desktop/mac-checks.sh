#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
xcrun clang -fobjc-arc -fblocks -mmacosx-version-min=14.0 -Wall -Werror \
  -framework AppKit -framework ApplicationServices -framework ScreenCaptureKit \
  -framework CoreGraphics -framework Carbon -framework Foundation \
  tests/desktop/mac-checks.m -o "$tmp/mac-checks"
"$tmp/mac-checks"
