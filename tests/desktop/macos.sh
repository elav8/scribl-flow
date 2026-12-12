#!/bin/bash
# Install and launch only the new public build, on a disposable hosted runner.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_OS:-}" == macOS ]]
root="$(mktemp -d)"
mounted="$root/volume"
mkdir "$mounted" "$root/Applications"
app="$root/Applications/scribl-flow.app"
hdiutil verify "$1"/dmg/*.dmg
hdiutil attach "$1"/dmg/*.dmg -nobrowse -readonly -mountpoint "$mounted"
trap 'hdiutil detach "$mounted" || true' EXIT
ditto "$mounted/scribl-flow.app" "$app"
codesign --verify --strict --deep "$app"
binary="Contents/MacOS/scribl-flow"
cmp "$mounted/scribl-flow.app/$binary" "$app/$binary"
architectures="$(lipo -archs "$app/$binary")"
echo "$architectures"
[[ " $architectures " == *" x86_64 "* && " $architectures " == *" arm64 "* ]]
"$app/Contents/MacOS/scribl-flow" &
pid=$!
trap 'kill "$pid" || true; hdiutil detach "$mounted" || true' EXIT
sleep 4
kill -0 "$pid"
ps -p "$pid" -o pid=,rss=,%cpu=,etime=,comm=
kill "$pid"
wait "$pid" || [[ $? == 143 ]]
trap 'hdiutil detach "$mounted" || true' EXIT
mv "$app" "$root/removed.app"
test ! -e "$app"
echo 'Verified the universal bundle, installed binary, launch and removal.'
