// Native tests use the actual attached display geometry and a private pasteboard.
// No capture, access prompts, pointer movement or visible windows.
#import "../../src-tauri/native/macos.m"
#include <assert.h>

static void displays(void) {
    NSArray<NSScreen *> *screens = NSScreen.screens;
    assert(screens.count);
    NSWindow *overlay = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 64, 64)
        styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    for (NSScreen *screen in screens) {
        NSRect f = screen.frame;
        CGFloat scale = screen.backingScaleFactor;
        NSPoint samples[] = {
            NSMakePoint(NSMidX(f), NSMidY(f)),
            NSMakePoint(NSMinX(f) + 0.5, NSMinY(f) + 0.5),
            NSMakePoint(NSMaxX(f) - 0.5, NSMinY(f) + 0.5),
            NSMakePoint(NSMinX(f) + 0.5, NSMaxY(f) - 0.5),
            NSMakePoint(NSMaxX(f) - 0.5, NSMaxY(f) - 0.5),
        };
        // A mouse position at the menu bar is exactly maxY in AppKit.
        NSPoint top = NSMakePoint(NSMidX(f), NSMaxY(f));
        if (screenAt(top) != screen) {
            fputs("Menu-bar edge mapped to another display\n", stderr);
            exit(1);
        }
        SFDisplay display;
        for (size_t i = 0; i < sizeof(samples) / sizeof(*samples); i++) {
            assert(displayAt(samples[i], &display));
            assert(display.id == screenID(screen) && display.scale == scale);
            assert(display.width == llround(f.size.width * scale));
            assert(display.height == llround(f.size.height * scale));
            assert(display.x == llround(f.origin.x) && display.y == llround(f.origin.y));
        }
        assert(sf_position((__bridge void *)overlay, display));
        assert(NSEqualRects(overlay.frame, f));
        assert(!overlay.visible);
        printf("Display %u x %u at %.2fx (%d, %d), corners and overlay frame OK\n",
               display.width, display.height, scale, display.x, display.y);
    }
}

static void clipboard(void) {
    NSPasteboard *board = [NSPasteboard pasteboardWithUniqueName];
    NSData *png = [NSData dataWithContentsOfFile:@"tests/fixtures/dark-grid.png"];
    assert(png.length);
    uint64_t owner = copyPNG(board, png.bytes, png.length);
    assert(owner && owner == (uint64_t)board.changeCount);
    assert([[board dataForType:NSPasteboardTypePNG] isEqual:png]);
    [board clearContents];
    assert([board setString:@"replacement" forType:NSPasteboardTypeString]);
    assert(owner != (uint64_t)board.changeCount);
    [board releaseGlobally];
    puts("Private pasteboard PNG and generation change OK");
}

int main(void) {
    @autoreleasepool {
        [NSApplication.sharedApplication setActivationPolicy:NSApplicationActivationPolicyProhibited];
        displays();
        clipboard();
    }
    return 0;
}
