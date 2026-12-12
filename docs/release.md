# Preparing a test build

The Desktop workflow builds installers in GitHub Actions. It has read-only repository permissions. It does not tag a commit, upload release assets or publish a release.

1. Check the version in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` and `src-tauri/tauri.conf.json`. Review the [changelog](../CHANGELOG.md) and the [install guide](install.md).
2. Run the [local checks](../CONTRIBUTING.md#checks). Review the interaction and any changes to screen capture, clipboard or focus handling. Merge only the reviewed revision after both jobs pass.
3. Use a successful [Desktop push on develop](https://github.com/elav8/scribl-flow/actions/workflows/desktop.yml?query=branch%3Adevelop+event%3Apush). Record the full commit, run ID and both artifact IDs. A pull request run can build a temporary merge commit.
4. Download both archives. Compare each archive digest with GitHub's SHA-256 for that artifact. Verify `REVISION` inside each archive against the selected commit. Run the [installer checksum checks](install.md) and retain both installer digests. Archive and installer digests cover different files.
5. Review the install and uninstall evidence and the [desktop checks](verification.md). Test with a disposable draft. Record any missing first-launch, hardware or performance checks explicitly.
6. Prepare a **draft** on the exact commit. Include both Actions links, their expiry dates, the checksums, system requirements and warnings for the ad hoc Mac build and unsigned Windows installer. Include a link to build from source. Keep installers in Actions.
7. Confirm the release record has `draft: true`, the intended commit and zero assets. Confirm no public tag or published release appeared. Check that the download links open the intended artifacts for a signed-in reader.

## Verify downloads with GitHub CLI

For a shell with `gh`, `unzip` and `shasum`, set `RUN` to the successful push run ID and `REV` to its full reviewed commit. Use a new directory for each run.

```sh
set -eu
repo=elav8/scribl-flow
: "${RUN:?set RUN}" "${REV:?set REV}"
test "$(gh api "repos/$repo/actions/runs/$RUN" --jq '[.event,.head_branch,.conclusion,.head_sha] | join(" ")')" = "push develop success $REV"
mkdir "check-$RUN"
cd "check-$RUN"
for target in universal-apple-darwin x86_64-pc-windows-msvc; do
  name="scribl-flow-$target"
  meta=$(gh api "repos/$repo/actions/runs/$RUN/artifacts?name=$name" \
    --jq 'if .total_count == 1 and (.artifacts[0].expired == false) then .artifacts[0] | [.id, .digest] | @tsv else error("missing or expired artifact") end')
  id=$(printf '%s' "$meta" | cut -f1)
  digest=$(printf '%s' "$meta" | cut -f2)
  gh api "repos/$repo/actions/artifacts/$id/zip" > "$name.zip"
  test "sha256:$(shasum -a 256 "$name.zip" | cut -d' ' -f1)" = "$digest"
  unzip -q "$name.zip" -d "$name"
  test "$(cat "$name/REVISION")" = "$REV"
  (cd "$name" && shasum -a 256 -c SHA256SUMS)
done
```

Artifacts expire. If an archive has expired, prepare a new verified build and update the draft with that run’s revision, checksums and expiry dates. Publication is a separate decision.
