#!/bin/bash
# A native draft needs a bundle identity. Running the Swift file as a shell
# script would make a safe auto-paste check reject the test application.
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
root="$tmp/RidgeDraft.app/Contents"
mkdir -p "$root/MacOS"
cat > "$root/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>org.example.scribl-test.draft</string>
  <key>CFBundleName</key><string>RidgeDraft</string>
  <key>CFBundleExecutable</key><string>RidgeDraft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
swiftc tests/desktop/NativeDraft.swift -o "$root/MacOS/RidgeDraft"
codesign --force --sign - "$tmp/RidgeDraft.app"
echo "Local test application at $tmp/RidgeDraft.app"
"$root/MacOS/RidgeDraft"
