# Install a test build

The test installers are available through [GitHub Actions](https://github.com/elav8/scribl-flow/actions/workflows/desktop.yml?query=branch%3Adevelop+event%3Apush). There is no published release yet.

1. [Sign in to GitHub](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts) and open the latest successful **Desktop** push on **develop**.
2. In **Artifacts**, download the zip for your computer and extract it.
3. Compare `REVISION` with the run’s full commit. Verify the installer using the instructions below. The included checksum detects download errors. It does not certify the publisher.

| Computer | Artifact | Installer |
| --- | --- | --- |
| Mac with Apple silicon or Intel, macOS 14+ | `scribl-flow-universal-apple-darwin` | `.dmg` |
| Windows x64 with Edge WebView2 | `scribl-flow-x86_64-pc-windows-msvc` | `.exe` |

If a build has expired, use a newer successful run or [build from source](../CONTRIBUTING.md).

## Mac

From the extracted directory, run `shasum -a 256 -c SHA256SUMS`. Expect **OK**. Open the disk image, drag **scribl-flow** to Applications, eject the image and open the installed app. The cursive **s** appears in the menu bar.

The build is ad hoc signed, without Apple Developer ID or notarization. macOS may refuse to open it. Review [Apple’s guidance on opening apps](https://support.apple.com/en-us/102445) and proceed only if you trust the exact build. A managed Mac may require administrator approval. Leave system protections enabled.

- **Screen capture** lets you draw on a still of the display. Use the in-app **Allow screen access** button or right-click the menu bar icon and choose **Allow screen capture…**. In System Settings → Privacy & Security → [Screen & System Audio Recording](https://support.apple.com/guide/mac-help/mchld6aa7d23/mac), enable the installed copy. The app does not record audio. You can keep using Blank without this permission.
- **Accessibility** is optional. For automatic insertion, click **Allow access…** beside Auto-paste and approve the installed copy under [Accessibility](https://support.apple.com/guide/mac-help/allow-accessibility-apps-to-access-your-mac-mh43185/mac). Manual paste needs no Accessibility grant for scribl-flow.

Quit and reopen if macOS asks. Replacing an ad hoc signed build may require approving the new copy. The default shortcut avoids [Control + Command + D](https://support.apple.com/en-us/102650), which macOS uses for definitions.

## Windows

From the extracted directory, run the following in PowerShell. It stops if the installer differs from the recorded checksum.

```powershell
$expected = ((Get-Content -LiteralPath .\SHA256SUMS -Raw) -split '\s+')[0]
$installer = @(Get-ChildItem -File -Filter '*.exe')
if ($installer.Count -ne 1 -or (Get-FileHash -LiteralPath ($installer[0].FullName) -Algorithm SHA256).Hash -ne $expected) {
  throw 'Installer verification failed'
}
'OK'
```

Open the verified setup executable. It installs for the current user. Look for the **s** in the system tray, including hidden icons. [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) may need a first-time download.

This installer is unsigned. [Microsoft Defender SmartScreen](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation) may warn about the publisher. Follow your computer’s policy. If you cannot verify or run the binary, use the source build instead.

## First sketch

Focus a disposable draft that accepts images. Tap **Control + Shift + D** on Mac or **Ctrl + Shift + Space** on Windows, press **B**, draw a smiley and tap the same shortcut. The result should be a tightly cropped white image. Paste it manually if the destination did not receive it.

If you finish on Screen while capture is still pending and the capture fails, your ink stays open on white. Check the sketch and press the shortcut again to copy it, or press **Esc** to discard it.

If the shortcut is occupied, click the shortcut in settings and press a new combination. You can also start a sketch by clicking **Draw Mode** under the shortcut. The sample pad only previews the pen.

## Updating and uninstalling

Quit from the icon’s context menu before replacing the app. Updates are manual. To remove the app, turn off **Start at login** or **Start with Windows**, quit, then move the Mac app to Trash or use **Installed apps** in Windows Settings. Remove any optional Mac permissions in Privacy & Security.

To reset saved preferences, quit first. The settings file is `~/Library/Application Support/com.elav8.scribl-flow/marker.json` on Mac and `%APPDATA%\com.elav8.scribl-flow\marker.json` on Windows. It contains only the five preferences.
