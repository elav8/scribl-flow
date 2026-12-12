// A disposable local paste target for macOS. No network, files, monitoring or event synthesis.
// Run from the repository root with bash tests/desktop/draft-mac.sh.
import AppKit

final class Draft: NSTextView {
    var title = ""
    var images = 0
    weak var result: NSTextField?

    override func paste(_ sender: Any?) {
        // Only accept an explicit image paste into this isolated test document.
        guard let data = NSPasteboard.general.data(forType: .png),
              let image = NSBitmapImageRep(data: data) else {
            result?.stringValue = "No PNG in this paste"
            return
        }
        images += 1
        let w = image.pixelsWide, h = image.pixelsHigh
        let paper = image.colorAt(x: 3, y: 3)?.usingColorSpace(.sRGB)
        let white = paper.map { min($0.redComponent, $0.greenComponent, $0.blueComponent) > 0.99 } ?? false
        result?.stringValue = "\(title) · image \(images) · \(w) × \(h) · \(white ? "white" : "color") corner"
        let preview = NSImage(data: data)!
        let scale = min(1, min(210 / preview.size.width, 106 / preview.size.height))
        preview.size = NSSize(width: preview.size.width * scale, height: preview.size.height * scale)
        let attachment = NSTextAttachment()
        attachment.image = preview
        textStorage?.append(NSAttributedString(attachment: attachment))
    }

    override func insertNewline(_ sender: Any?) {
        result?.stringValue = "Unexpected Return"
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let menu = NSMenu()
let appMenu = NSMenu()
let fileMenu = NSMenuItem()
fileMenu.submenu = appMenu
menu.addItem(fileMenu)
appMenu.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
let edit = NSMenuItem()
let editMenu = NSMenu(title: "Edit")
editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
edit.submenu = editMenu
menu.addItem(edit)
app.mainMenu = menu
let frame = NSRect(x: 0, y: 0, width: 1120, height: 620)
let window = NSWindow(contentRect: frame, styleMask: [.titled,.closable,.miniaturizable],
                      backing: .buffered, defer: false)
window.title = "Ridge · Local paste test"
window.isReleasedWhenClosed = false
let content = window.contentView!
let imageView = NSImageView(frame: NSRect(x: 24, y: 52, width: 776, height: 520))
guard let image = NSImage(contentsOfFile: "tests/fixtures/dark-grid.png") else {
    fatalError("Run from the repository root")
}
imageView.image = image
imageView.imageScaling = .scaleProportionallyUpOrDown
imageView.setAccessibilityLabel("Six logo designs")
content.addSubview(imageView)
func label(_ text: String, x: CGFloat, y: CGFloat) -> NSTextField {
    let field = NSTextField(labelWithString: text)
    field.frame = NSRect(x: x, y: y, width: min(540, 1110 - x), height: 24)
    field.font = NSFont.systemFont(ofSize: 15, weight: .medium)
    content.addSubview(field)
    return field
}
let status = label("No image pasted", x: 24, y: 16)
let active = label("Inactive", x: 452, y: 16)
let changeFocus = NSButton(checkboxWithTitle: "Switch draft on return", target: nil, action: nil)
changeFocus.frame = NSRect(x: 830, y: 14, width: 270, height: 26)
content.addSubview(changeFocus)
let center = NotificationCenter.default
let becameKey = center.addObserver(forName: NSWindow.didBecomeKeyNotification, object: window, queue: .main) { _ in
    if changeFocus.state == .on {
        changeFocus.state = .off
        window.makeFirstResponder(second)
    }
    active.stringValue = "Active draft"
}
let lostKey = center.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: .main) { _ in
    active.stringValue = "Inactive"
}
func draft(_ title: String, y: CGFloat) -> Draft {
    _ = label(title, x: 830, y: y + 164)
    let field = Draft(frame: NSRect(x: 830, y: y, width: 260, height: 160))
    field.title = title
    field.setAccessibilityLabel(title)
    field.result = status
    field.isRichText = true
    field.importsGraphics = true
    field.isEditable = true
    field.textContainerInset = NSSize(width: 10, height: 8)
    content.addSubview(field)
    return field
}
final class DraftWindowActions: NSObject {
    @objc func activateDraft(_ sender: Any) {
        // A background test window can have a first responder while the
        // foreground application is still a different process.
        NSApp.activate()
        window.makeKeyAndOrderFront(sender)
        window.makeFirstResponder(first)
        if !NSApp.isActive {
            let config = NSWorkspace.OpenConfiguration()
            config.activates = true
            config.createsNewApplicationInstance = false
            NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: config)
        }
    }
}
let actions = DraftWindowActions()
let activateButton = NSButton(title: "Focus first draft", target: actions,
                              action: #selector(DraftWindowActions.activateDraft(_:)))
activateButton.frame = NSRect(x: 580, y: 5, width: 160, height: 38)
content.addSubview(activateButton)
let first = draft("Design draft", y: 380)
let second = draft("Separate draft", y: 160)
let field = NSTextField(frame: NSRect(x: 830, y: 60, width: 260, height: 28))
field.placeholderString = "Single line"
content.addSubview(field)
// Center the test board on the current display, leaving the rest of the desktop alone.
if let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) {
    let bounds = screen.frame
    window.setFrameOrigin(NSPoint(x: bounds.midX - window.frame.width / 2,
                                  y: bounds.midY - window.frame.height / 2))
} else {
    window.center()
}
let launched = center.addObserver(forName: NSApplication.didFinishLaunchingNotification, object: app, queue: .main) { _ in
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(first)
    app.activate()
}
let closed = center.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main) { _ in
    app.terminate(nil)
}
app.run()
