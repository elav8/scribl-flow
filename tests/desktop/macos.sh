#!/bin/bash
# Install and launch only the new public build, on a disposable hosted runner.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_OS:-}" == macOS ]]
bash tests/desktop/mac-checks.sh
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
SCRIBL_TIMINGS=1 "$app/$binary" 2>"$root/app.log" &
pid=$!
trap 'kill "$pid" || true; hdiutil detach "$mounted" || true' EXIT
sleep 4
kill -0 "$pid"
ps -p "$pid" -o pid=,rss=,%cpu=,etime=,comm=
# The second invocation must route to the running menu bar app, activate
# the overlay and leave an empty sketch open without writing the clipboard.
"$app/$binary" --draw
for _ in {1..100}; do
  if grep -q '^scribl-flow activation ' "$root/app.log"; then break; fi
  sleep 0.1
done
kill -0 "$pid"
grep '^scribl-flow activation ' "$root/app.log"
if grep -q '^scribl-flow finish to clipboard ' "$root/app.log"; then
  echo 'Unexpected clipboard write on activation'
  exit 1
fi
kill "$pid"
wait "$pid" || [[ $? == 143 ]]
trap 'hdiutil detach "$mounted" || true' EXIT
mv "$app" "$root/removed.app"
test ! -e "$app"
echo 'Verified the universal bundle, installed binary, launch, Draw Mode activation and removal.'
