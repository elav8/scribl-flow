#!/bin/bash
# Install and launch only the new public build, on a disposable hosted runner.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_OS:-}" == macOS ]]
root="$(mktemp -d)"
mounted="$root/volume"
mkdir "$mounted" "$root/Applications"
app="$root/Applications/scribl-flow.app"
source_app="$1/macos/scribl-flow.app"
hdiutil attach "$1"/dmg/*.dmg -nobrowse -readonly -mountpoint "$mounted"
trap 'hdiutil detach "$mounted" || true' EXIT
ditto "$mounted/scribl-flow.app" "$app"
codesign --verify --strict --deep "$app"
cmp "$source_app/Contents/MacOS/scribl-flow" "$app/Contents/MacOS/scribl-flow"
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
