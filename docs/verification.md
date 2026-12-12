# Verification and limits

Each [Desktop run](https://github.com/elav8/scribl-flow/actions/workflows/desktop.yml) records a separate result for each platform. Check the commit in the artifact’s `REVISION` before comparing builds. These measurements cover the listed development builds and machines.

## What we tested

| Path | Evidence |
| --- | --- |
| Mac | Installed a universal app and tried the global shortcut, multiple strokes, a screen crop and white paper. A local AppKit editor received a complete two-stroke drawing in the original draft. Switching drafts on return left both drafts unchanged and kept the image available for manual paste. Without screen access, the app offered Blank. A system shortcut conflict kept the previous binding. The display checks include the exact top edge where the menu bar sits. |
| Windows | Installed the x64 app on an interactive hosted desktop. Held the first chord through two strokes, released it, then pressed again during a drag. Verified the clipboard pixels, original window focus and a single paste into Rich Edit. Tested Escape, a busy shortcut, loss of focus, a busy or replaced clipboard, delayed paste and a changed input. Verified the startup switch persisted on restart, changed only the current user’s entry and could be disabled. Uninstall removed the enabled startup entry. |
| Browser and Electron | Ran local editable fixtures in Chromium and Electron on the hosted Windows desktop. Each received the first image, then changed focused inputs on return. Neither received a second paste or a Return. Accessibility was enabled in the test hosts. |
| Displays | Checked native placement on three attached Mac displays at 1× and 2×, including a negative origin. Renderer tests clip against all four edges at 1×, 1.25×, 1.5× and 2×. Windows tests send suspend and display-change notifications to the app’s own overlay. |
| Context crop | `pnpm bench` exercises the production Rust detector and TypeScript bounds on 36 rendered layouts, six sample logos and two gestures. All 432 cases contained the full intended mark and excluded neighboring marks. |

Detection uses local contrast, spacing and geometry. Text, textured backgrounds and overlapping designs can give a tight crop or include unwanted pixels. Check the blue outline and draw around the context you need. The app takes one display at a time. The frame limit is 50,331,648 pixels.

Auto-paste is best effort. The app can verify a writable text area without knowing whether that app accepts images. It checks focus and the clipboard again before the attempt. If verification fails, modifiers stay down or focus returns too slowly, use the clipboard. The app never invokes Send. These fixtures do not establish compatibility with every agent, browser or editor.

## Performance samples

[Build ae305fb](https://github.com/elav8/scribl-flow/actions/runs/48939655198) introduced the single toggle. The Windows host had a 1024 × 768 desktop. The local Mac was an Apple M5 Max running macOS 26.6.2. The Mac timing sample used the installed app’s `--draw` entry and **Copy** in a test editor. The Windows timings used the global shortcut.

| Measurement | Local Mac | Hosted Windows |
| --- | --- | --- |
| Overlay focus, target below 100 ms | 102.35 ms on first activation | 10 of 11 under 100 ms, range 39.82–447.36 ms |
| Capture available to Rust, from activation start | 341.86 ms | 43.30–449.05 ms |
| Finish to system clipboard, target below 150 ms | 14.49 ms | 4.77–13.96 ms |
| Main process CPU while idle | 0.01 CPU seconds over 10 seconds | 0 CPU ms over 1.25 seconds |
| Main process resident memory | 121 MiB after drawing | 24 MiB before drawing |
| Installer size, target below 10 MB | 3,973,950 bytes | 1,381,245 bytes |

Focus measures when the overlay becomes active. On Mac, capture runs alongside drawing. Finishing before a frame is ready can add capture time. The idle samples exclude separate webview processes and were taken at different stages of use. Timing output is opt-in with `SCRIBL_TIMINGS=1`. It records stages and durations without window names, field contents or pixels.

**Rendering target of 60 FPS.** A Chromium harness sends four samples per animation frame for 120 frames. At 1920 × 1080 and 3840 × 2160 pixels the local Mac and hosted Windows browser both measured 60 FPS, with a 16.7 ms 95th-percentile frame interval. Two local WebKit 27.2 runs measured 59.49–60 FPS with a 17 ms 95th-percentile interval. The hosted Mac Chromium run measured 37 and 35 FPS. A [follow-up Mac check](https://github.com/elav8/scribl-flow/actions/runs/48940179318/job/150522969247) measured 18 FPS even at rest. These are browser timings with simulated desktop calls. They do not measure native display refresh or input-to-photon latency.

## Reproduce a desktop check

1. [Install a test build](install.md). Quit any other running copy. Use a synthetic image and disposable drafts. The test replaces the clipboard.
2. On Mac, run `bash tests/desktop/mac-checks.sh` to test display geometry and an isolated pasteboard. Run `bash tests/desktop/draft-mac.sh` to open a local editor with two drafts and a logo board. Windows desktop automation runs only on disposable hosted runners.
3. Focus the first draft. Hold the shortcut while drawing two strokes, release the keys, then press the shortcut again during a drag. Confirm that the drawing stays open on release and the pasted image includes the last stroke without the guide or controls.
4. Repeat with **B**. Check the white background. Toggle back to Screen with the same ink. Undo one stroke and verify the rest retain their original color and width.
5. Test a changed draft, single-line input and disabled auto-paste. Confirm the image is available for manual paste and nothing is sent. Check that Escape, empty drawings and interrupted sessions preserve the prior clipboard.
6. Repeat on secondary displays with different scaling. Try a display change during drawing, then start a fresh session. Record the actual displays, app revision and any mismatch.

## Remaining manual coverage

Hosted installs verify the payload, launch and removal. They do not reproduce every first-open warning from a browser download. Intel Mac execution, a mixed-DPI Windows workstation, physical sleep and wake, and permission revocation during a stroke still need manual coverage. Use a test account for permission changes. Do not disable operating system protections.
