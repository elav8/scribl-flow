# scribl-flow

Draw what you mean. Hold one shortcut, mark up a logo, a design or a line of text, then release to copy the marked area. Paste it into a conversation with an agent or a teammate.

**In development for macOS and Windows.** The first desktop builds are being tested. [Follow development](https://github.com/elav8/scribl-flow/actions) or [build from source](CONTRIBUTING.md).

## One shortcut, two gestures

| Gesture | Result |
| --- | --- |
| Hold and drag | Draw over the screen. Release the shortcut to copy. |
| Tap | Keep drawing as long as you want. Tap the same shortcut to finish. |
| B | Switch between a blank canvas and the screen, keeping your marks. |
| ⌘Z or Ctrl+Z | Undo the most recent stroke. |
| Escape | Cancel and leave the clipboard alone. |

The default shortcut is **Control + Shift + D** on macOS and **Ctrl + Shift + Space** on Windows. Change it from the menu bar or system tray.

## Private by design

The app is designed to process a single screenshot in memory when you invoke it. The crop follows your marks and nearby shapes. No account, model, API key or upload is needed. Check the outline for anything sensitive before you finish. Your operating system and clipboard managers may keep copied images.

Auto-paste targets a compatible draft only when its identity can be verified. It never sends a message. Turn it off if you prefer to paste manually.

[MIT licensed](LICENSE).
