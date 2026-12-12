# Contributing

Use a Mac or Windows machine with the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/), stable Rust, Node.js 22.22 or newer and pnpm 12. On macOS install Xcode and its command line tools. On Windows use the MSVC Rust toolchain, Visual Studio C++ build tools and WebView2.

```sh
git clone https://github.com/elav8/scribl-flow.git
cd scribl-flow
pnpm install --frozen-lockfile
pnpm tauri dev
```

Look for the marker icon in your menu bar or notification area. Exit any other copy before testing shortcuts.

## Checks

```sh
pnpm check
pnpm exec playwright install chromium
pnpm test
cd src-tauri
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Build a native package with `pnpm tauri build` from the repository root.

Please describe the gesture, OS, display scale and expected clipboard output when reporting an issue. Use synthetic designs and empty test drafts. Keep personal screenshots, clipboard contents, signing material and local paths out of issues, recordings and commits. Include a regression test for behavior changes.
