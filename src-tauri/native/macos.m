#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <Carbon/Carbon.h>

typedef struct {
    uint32_t id, width, height;
    int32_t x, y;
    double scale;
} SFDisplay;

static uint32_t screenID(NSScreen *screen) {
    return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}

static NSScreen *pointerScreen(void) {
    NSPoint cursor = NSEvent.mouseLocation;
    for (NSScreen *s in NSScreen.screens) {
        if (NSPointInRect(cursor, s.frame)) return s;
    }
    return NSScreen.mainScreen;
}

bool sf_display(SFDisplay *out) {
    NSScreen *screen = pointerScreen();
    if (!screen) return false;
    NSRect frame = screen.frame;
    double scale = screen.backingScaleFactor;
    *out = (SFDisplay) {
        screenID(screen), llround(frame.size.width * scale), llround(frame.size.height * scale),
        llround(frame.origin.x), llround(frame.origin.y), scale
    };
    return true;
}

bool sf_position(void *handle, SFDisplay display) {
    NSWindow *window = (__bridge NSWindow *)handle;
    for (NSScreen *screen in NSScreen.screens) {
        if (screenID(screen) != display.id) continue;
        window.level = NSScreenSaverWindowLevel - 1;
        window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorStationary;
        window.movable = NO;
        window.animationBehavior = NSWindowAnimationBehaviorNone;
        [window setFrame:screen.frame display:YES];
        return true;
    }
    return false;
}

void sf_preferences(void *handle) {
    NSWindow *window = (__bridge NSWindow *)handle;
    NSScreen *screen = pointerScreen();
    NSRect area = screen.visibleFrame;
    NSRect frame = window.frame;
    NSPoint pointer = NSEvent.mouseLocation;
    CGFloat x = MAX(NSMinX(area), MIN(NSMaxX(area) - NSWidth(frame), pointer.x - NSWidth(frame) / 2));
    window.level = NSPopUpMenuWindowLevel;
    window.animationBehavior = NSWindowAnimationBehaviorNone;
    [window setFrameTopLeftPoint:NSMakePoint(round(x), NSMaxY(area) + 8)];
}

// A timeout must not leave ScreenCaptureKit holding a pointer into a freed Rust Vec.
// Only copy to the caller's buffer on this thread, after the callback has finished.
int sf_capture(SFDisplay display, uint8_t *pixels) {
    @autoreleasepool {
        if (!CGPreflightScreenCaptureAccess()) return 1;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        __block NSData *result = nil;
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES
          completionHandler:^(SCShareableContent *content, NSError *error) {
            SCDisplay *target = nil;
            for (SCDisplay *s in content.displays) {
                if (s.displayID == display.id) target = s;
            }
            if (error || !target) { dispatch_semaphore_signal(ready); return; }
            NSMutableArray<SCRunningApplication *> *excluded = [NSMutableArray array];
            for (SCRunningApplication *app in content.applications) {
                if (app.processID == getpid()) [excluded addObject:app];
            }
            if (!excluded.count) { dispatch_semaphore_signal(ready); return; }
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:target
                excludingApplications:excluded exceptingWindows:@[]];
            if (@available(macOS 14.2, *)) filter.includeMenuBar = YES;
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            config.width = display.width;
            config.height = display.height;
            config.showsCursor = NO;
            [SCScreenshotManager captureImageWithFilter:filter configuration:config
              completionHandler:^(CGImageRef image, NSError *error) {
                @autoreleasepool {
                    if (error || !image || CGImageGetWidth(image) != display.width ||
                        CGImageGetHeight(image) != display.height) {
                        dispatch_semaphore_signal(ready);
                        return;
                    }
                    size_t row = (size_t)display.width * 4;
                    NSMutableData *data = [NSMutableData dataWithLength:row * display.height];
                    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                    CGContextRef ctx = CGBitmapContextCreate(data.mutableBytes, display.width,
                        display.height, 8, row, space, kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
                    CGColorSpaceRelease(space);
                    if (ctx) {
                        CGContextDrawImage(ctx, CGRectMake(0, 0, display.width, display.height), image);
                        CGContextRelease(ctx);
                        result = data;
                    }
                    dispatch_semaphore_signal(ready);
                }
            }];
        }];
        if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC)) != 0 ||
            !result) return 2;
        memcpy(pixels, result.bytes, result.length);
        return 0;
    }
}

void sf_request_capture(void) {
    if (!CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess()) {
        NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"];
        [NSWorkspace.sharedWorkspace openURL:url];
    }
}

bool sf_paste_access(void) { return AXIsProcessTrusted(); }
void sf_request_paste(void) {
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

int32_t sf_foreground(void) {
    @autoreleasepool {
        return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    }
}

void sf_restore(int32_t pid) {
    if (pid <= 0 || pid == getpid() || sf_foreground() != getpid()) return;
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    [NSApp yieldActivationToApplication:app];
    [app activateWithOptions:0];
}

uint64_t sf_copy_png(const uint8_t *bytes, size_t size) {
    @autoreleasepool {
        NSPasteboardItem *item = [NSPasteboardItem new];
        NSData *data = [NSData dataWithBytes:bytes length:size];
        if (![item setData:data forType:NSPasteboardTypePNG]) return 0;
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        if (![board writeObjects:@[item]]) return 0;
        return (uint64_t)board.changeCount;
    }
}

// Keep opaque references to the same draft and window. Never request AXValue,
// selected text, the clipboard contents, or text surrounding the insertion point.
@interface SFDraft : NSObject
@property(nonatomic) pid_t pid;
@property(nonatomic, strong) id element;
@property(nonatomic, strong) id window;
@end
@implementation SFDraft
@end

static id attribute(id object, CFStringRef key) {
    if (!object) return nil;
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue((__bridge AXUIElementRef)object, key, &value) != kAXErrorSuccess) return nil;
    return CFBridgingRelease(value);
}

static SFDraft *focusedDraft(pid_t pid) {
    if (pid <= 0 || pid == getpid() || sf_foreground() != pid || !AXIsProcessTrusted()) return nil;
    NSString *bundle = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    if (!bundle.length) return nil;
    for (NSString *name in @[@"terminal", @"iterm", @"ghostty", @"wezterm", @"alacritty", @"kitty", @"warp-terminal"]) {
        if ([bundle.lowercaseString containsString:name]) return nil;
    }
    id app = CFBridgingRelease(AXUIElementCreateApplication(pid));
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)app, 0.04);
    id window = attribute(app, kAXFocusedWindowAttribute);
    id field = attribute(app, kAXFocusedUIElementAttribute);
    if (!field || !window || CFGetTypeID((__bridge CFTypeRef)field) != AXUIElementGetTypeID()) return nil;
    AXUIElementRef target = (__bridge AXUIElementRef)field;
    AXUIElementSetMessagingTimeout(target, 0.04);
    if (![attribute(field, kAXRoleAttribute) isEqual:(__bridge NSString *)kAXTextAreaRole] ||
        ![attribute(field, kAXFocusedAttribute) isEqual:@YES] ||
        ![attribute(field, kAXEnabledAttribute) isEqual:@YES] ||
        ![attribute(field, kAXWindowAttribute) isEqual:window]) return nil;
    Boolean writable = false;
    if (AXUIElementIsAttributeSettable(target, kAXValueAttribute, &writable) != kAXErrorSuccess ||
        !writable || sf_foreground() != pid) return nil;
    SFDraft *draft = [SFDraft new];
    draft.pid = pid;
    draft.window = window;
    draft.element = field;
    return draft;
}

void *sf_draft(int32_t pid) {
    @autoreleasepool { return (__bridge_retained void *)focusedDraft(pid); }
}
void sf_release_draft(void *ptr) { CFBridgingRelease(ptr); }

uint32_t sf_modifiers(void) {
    CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
    return ((flags & kCGEventFlagMaskControl) ? 1 : 0) |
           ((flags & kCGEventFlagMaskShift) ? 2 : 0) |
           ((flags & kCGEventFlagMaskAlternate) ? 4 : 0) |
           ((flags & kCGEventFlagMaskCommand) ? 8 : 0);
}

bool sf_paste(void *ptr, uint64_t sequence) {
    @autoreleasepool {
        SFDraft *original = (__bridge SFDraft *)ptr;
        if (!original || !sequence || sf_modifiers() != 0 || NSEvent.pressedMouseButtons != 0) return false;
        SFDraft *now = focusedDraft(original.pid);
        if (!now || ![original.element isEqual:now.element] || ![original.window isEqual:now.window]) return false;
        CGEventRef down = CGEventCreateKeyboardEvent(NULL, kVK_ANSI_V, true);
        CGEventRef up = CGEventCreateKeyboardEvent(NULL, kVK_ANSI_V, false);
        bool ok = down && up && sf_foreground() == original.pid && !sf_modifiers() &&
            !NSEvent.pressedMouseButtons && NSPasteboard.generalPasteboard.changeCount == (NSInteger)sequence;
        if (ok) {
            CGEventSetFlags(down, kCGEventFlagMaskCommand);
            CGEventSetFlags(up, kCGEventFlagMaskCommand);
            CGEventPostToPid(original.pid, down);
            CGEventPostToPid(original.pid, up);
        }
        if (down) CFRelease(down);
        if (up) CFRelease(up);
        return ok;
    }
}
