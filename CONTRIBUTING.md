# Contributing

Use the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/), stable Rust, Node.js 22.22 or newer and pnpm 12. CI uses Node 24 and the pnpm version pinned in `package.json`. On macOS 14+ install Xcode and its command line tools. On Windows x64 use the MSVC Rust toolchain, Visual Studio C++ build tools and WebView2.

```sh
git clone https://github.com/elav8/scribl-flow.git
cd scribl-flow
pnpm install --frozen-lockfile
pnpm tauri dev
```

Quit any installed copy before testing the shortcut. Look for the **s** in the menu bar or system tray. The app starts in the background. A second launch opens settings. Pass `--draw` to the installed executable to open Draw Mode directly.

## How the parts fit together

- [The session state machine](src-tauri/src/session.rs) owns press, release, cancel, copy and paste eligibility. [The runtime](src-tauri/src/runtime.rs) connects those events to the two webviews.
- [Native adapters](src-tauri/src/platform) handle display placement, one-frame capture and clipboard delivery. [AppKit integration](src-tauri/native/macos.m) also checks focus and OS shortcut reservations.
- [Crop detection](src-tauri/src/crop/mod.rs) runs on the captured frame. [Ink and crop geometry](src/ink.ts) map strokes to display pixels. The [overlay](src/overlay.ts) uses the same bounds for the guide and the exported image.
- [Settings](src/settings.ts) shares the marker with the practice pad. [Preferences](src-tauri/src/preferences.rs) validates and saves changes.

## Checks

On Mac also install the WebKit test browser with `pnpm exec playwright install webkit`. Run `pnpm exec playwright test --browser webkit` to exercise the Mac rendering engine.

```sh
pnpm build
pnpm exec playwright install chromium
pnpm test
pnpm bench
cd src-tauri
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Run platform checks and packaging from the repository root. See [verification](docs/verification.md) and [the candidate checklist](docs/release.md).

### Mac

```sh
bash tests/desktop/mac-checks.sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm tauri build --target universal-apple-darwin --bundles dmg --ci -- --locked
```

### Windows

```powershell
pnpm tauri build --target x86_64-pc-windows-msvc --bundles nsis --no-binary-patching --ci -- --locked
```

Look in `src-tauri/target/<target>/release/bundle/` for the installer. Run `pnpm icons` after editing [the original mark](assets/mark.svg). Use `pnpm demo` with Chromium and FFmpeg installed to regenerate the sample GIF and both settings images from local fixtures.

## Sharing a development session

The text in `code-sessions/` is a historical conversation. For any future transcript, get the participants’ consent, export only visible messages and review the exact text before staging it. Keep raw logs, images, private links, personal details and credentials outside the repository.

## Proposing a change

Fork the repository and open a pull request against `develop`. The Mac and Windows jobs must pass before merge. A maintainer approves CI runs from external contributors. The push to `develop` builds the test installers from the merged commit.

## Reporting a problem

For security or privacy concerns, use the [private reporting instructions](SECURITY.md).

Include the OS, display scale, exact gesture and expected clipboard result. Use synthetic designs and empty test drafts. Keep personal screenshots, clipboard contents, signing material and local paths out of issues, recordings and commits. Include a regression test for behavior changes.
