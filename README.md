<p align="center"><img src="assets/mark.svg" alt="" width="120"></p>

# scribl-flow

**Draw what you mean.** Press a shortcut, circle the part of a design you want changed, and press it again. The marked area is ready to paste into your agent or a teammate’s draft.

[Get a test build](docs/install.md) · [Build from source](CONTRIBUTING.md) · [How it works](#what-gets-copied) · [MIT license](LICENSE)

![Circle the sun on one logo, point to its new position and paste only that logo into a draft](docs/demo.gif)

*The demo uses the app’s pen and crop code on a sample logo board. A local test page simulates the shortcut, capture and clipboard.*

## One shortcut

On **macOS**, press **Control + Shift + D**. On **Windows**, press **Ctrl + Shift + Space**. Use your mouse or trackpad to click and drag. You can lift the pointer between strokes.

| To do this | Use this control |
| --- | --- |
| Open Draw Mode | Press the shortcut once. You can let go of the keys. |
| Copy the marked area | Press the same shortcut again or click **Copy**. |
| Sketch from scratch | Press **B** or click **Blank** in Draw Mode. Press **B** again to put the screen back behind your ink. |
| Correct a stroke | Press **⌘Z** on Mac or **Ctrl+Z** on Windows. |
| Leave without copying | Press **Esc**. An empty drawing also leaves the clipboard alone. |

Click the cursive **s** in the menu bar or system tray to try the marker. Choose from eight colors, set a 1–16 px width, record a shortcut, turn auto-paste on or off, or start at login. Changes save immediately. Right-click the icon to quit.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/settings-dark.png">
  <img src="docs/settings-light.png" alt="Marker settings with a practice pad, color swatches, size, shortcut and two switches" width="340">
</picture>

## What gets copied

The blue outline previews the PNG. Point near a distinct shape, such as a logo, and the crop can grow to include it. On busy images, draw around everything you want included. **Blank** gives you just your ink on white. The outline, pointer and toolbar stay out of the image.

Auto-paste starts on. It tries to insert the image only when it can verify the same editable draft before and after drawing. If the field, keyboard or clipboard check fails, use **⌘V** or **Ctrl+V** yourself. The destination needs to support image paste. The app never presses Enter or clicks Send.

## Where your work goes

At the start of a drawing, the app requests one still of the display under your pointer. It keeps the frame in memory so you can switch between Screen and Blank. You can draw on white without screen access. There is no recording loop, saved screenshot history, telemetry, model call, account or token cost.

Check the outline for sensitive details. Screenshots can include nearby content. Your system clipboard, clipboard managers, synced devices and the app receiving a paste can retain images.

## Status

This is an early desktop build for macOS 14+ and Windows x64. Test installers live in [GitHub Actions](https://github.com/elav8/scribl-flow/actions/workflows/desktop.yml?query=branch%3Adevelop+event%3Apush). The Mac build uses a local ad hoc signature. The Windows installer is unsigned. Read the [install guide](docs/install.md) before opening either one.

[Verification and limits](docs/verification.md) · [Changes](CHANGELOG.md) · [Report an issue](https://github.com/elav8/scribl-flow/issues) · [Report a security concern privately](SECURITY.md)

## How it started

A logo was easier to sketch on paper and photograph than to describe in a prompt. The [redacted development conversation](code-sessions/2026-12-12-first-build.txt) follows that first sketch through the decision to use one shortcut for drawing and copying.
