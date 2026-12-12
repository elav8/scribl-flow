#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <Carbon/Carbon.h>

typedef struct {
    uint32_t id, width, height;
    int32_t x, y;
    double scale;
} SFDisplay;

void sf_listen_for_changes(void (*changed)(void)) {
    void (^notify)(NSNotification *) = ^(NSNotification *event) { (void)event; changed(); };
    [NSNotificationCenter.defaultCenter
        addObserverForName:NSApplicationDidChangeScreenParametersNotification
        object:nil queue:NSOperationQueue.mainQueue usingBlock:notify];
    NSNotificationCenter *workspace = NSWorkspace.sharedWorkspace.notificationCenter;
    for (NSString *name in @[NSWorkspaceScreensDidSleepNotification, NSWorkspaceWillSleepNotification,
                             NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceDidWakeNotification]) {
        [workspace addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:notify];
    }
}

static uint32_t screenID(NSScreen *screen) {
    return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}

static NSScreen *screenAt(NSPoint cursor) {
    for (NSScreen *s in NSScreen.screens) {
        // AppKit mouse locations include the top edge and exclude the bottom.
        // On stacked displays this also disambiguates the shared boundary.
        if (NSMouseInRect(cursor, s.frame, NO)) return s;
    }
    return NSScreen.mainScreen;
}

static bool displayAt(NSPoint cursor, SFDisplay *out) {
    NSScreen *screen = screenAt(cursor);
    if (!screen) return false;
    NSRect frame = screen.frame;
    double scale = screen.backingScaleFactor;
    *out = (SFDisplay) {
        screenID(screen), llround(frame.size.width * scale), llround(frame.size.height * scale),
        llround(frame.origin.x), llround(frame.origin.y), scale
    };
    return true;
}

bool sf_display(SFDisplay *out) {
    return displayAt(NSEvent.mouseLocation, out);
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
    NSScreen *screen = screenAt(NSEvent.mouseLocation);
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
        [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:NO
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

static CGKeyCode physicalKey(NSString *trigger) {
    static const UInt32 codes[] = {
        kVK_ANSI_A, kVK_ANSI_B, kVK_ANSI_C, kVK_ANSI_D, kVK_ANSI_E, kVK_ANSI_F,
        kVK_ANSI_G, kVK_ANSI_H, kVK_ANSI_I, kVK_ANSI_J, kVK_ANSI_K, kVK_ANSI_L,
        kVK_ANSI_M, kVK_ANSI_N, kVK_ANSI_O, kVK_ANSI_P, kVK_ANSI_Q, kVK_ANSI_R,
        kVK_ANSI_S, kVK_ANSI_T, kVK_ANSI_U, kVK_ANSI_V, kVK_ANSI_W, kVK_ANSI_X,
        kVK_ANSI_Y, kVK_ANSI_Z, kVK_ANSI_0, kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3,
        kVK_ANSI_4, kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9,
    };
    if ([trigger isEqual:@"Space"]) return kVK_Space;
    if (!trigger.length) return UINT16_MAX;
    unichar key = [trigger characterAtIndex:trigger.length - 1];
    if (key >= 'A' && key <= 'Z') return codes[key - 'A'];
    if (key >= '0' && key <= '9') return codes[key - '0' + 26];
    return UINT16_MAX;
}

// System keyboard preferences include combinations that a global shortcut
// registration alone may not reject. Check at bind time only.
bool sf_reserved(const char *binding) {
    @autoreleasepool {
        NSArray<NSString *> *keys = [[NSString stringWithUTF8String:binding] componentsSeparatedByString:@"+"];
        UInt32 modifiers = 0;
        if ([keys containsObject:@"Control"]) modifiers |= controlKey;
        if ([keys containsObject:@"Alt"]) modifiers |= optionKey;
        if ([keys containsObject:@"Shift"]) modifiers |= shiftKey;
        if ([keys containsObject:@"Super"]) modifiers |= cmdKey;
        UInt32 code = physicalKey(keys.lastObject);
        CFArrayRef raw = NULL;
        if (CopySymbolicHotKeys(&raw) != noErr) return false;
        NSArray *assigned = CFBridgingRelease(raw);
        for (NSDictionary *entry in assigned) {
            if ([entry[(__bridge NSString *)kHISymbolicHotKeyEnabled] boolValue] &&
                [entry[(__bridge NSString *)kHISymbolicHotKeyCode] unsignedIntValue] == code &&
                [entry[(__bridge NSString *)kHISymbolicHotKeyModifiers] unsignedIntValue] == modifiers) return true;
        }
        return false;
    }
}

bool sf_paste_access(void) { return AXIsProcessTrusted(); }
void sf_request_paste(void) {
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

int32_t sf_foreground(void) {
    __block int32_t pid = 0;
    void (^query)(void) = ^{ pid = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier; };
    if (NSThread.isMainThread) query(); else dispatch_sync(dispatch_get_main_queue(), query);
    return pid;
}

void sf_restore(int32_t pid) {
    if (!NSThread.isMainThread) {
        dispatch_sync(dispatch_get_main_queue(), ^{ sf_restore(pid); });
        return;
    }
    if (pid <= 0 || pid == getpid() || sf_foreground() != getpid()) return;
    NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    if (!app || app.terminated) return;
    [NSApp yieldActivationToApplication:app];
    [app activateWithOptions:0];
}

static uint64_t copyPNG(NSPasteboard *board, const uint8_t *bytes, size_t size) {
    @autoreleasepool {
        NSPasteboardItem *item = [NSPasteboardItem new];
        NSData *data = [NSData dataWithBytes:bytes length:size];
        if (![item setData:data forType:NSPasteboardTypePNG]) return 0;
        // clearContents returns the generation we own. A later changeCount
        // can already belong to another app and must never authorize a paste.
        NSInteger generation = [board clearContents];
        if (![board writeObjects:@[item]]) return 0;
        return (uint64_t)generation;
    }
}

uint64_t sf_copy_png(const uint8_t *bytes, size_t size) {
    @autoreleasepool { return copyPNG(NSPasteboard.generalPasteboard, bytes, size); }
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

static bool focusedProcess(pid_t pid) {
    id system = CFBridgingRelease(AXUIElementCreateSystemWide());
    id front = attribute(system, kAXFocusedApplicationAttribute);
    if (!front || CFGetTypeID((__bridge CFTypeRef)front) != AXUIElementGetTypeID()) return false;
    pid_t current = 0;
    return AXUIElementGetPid((__bridge AXUIElementRef)front, &current) == kAXErrorSuccess && current == pid;
}

static bool frameOf(id object, CGRect *out) {
    id position = attribute(object, kAXPositionAttribute);
    id size = attribute(object, kAXSizeAttribute);
    return position && size &&
        CFGetTypeID((__bridge CFTypeRef)position) == AXValueGetTypeID() &&
        CFGetTypeID((__bridge CFTypeRef)size) == AXValueGetTypeID() &&
        AXValueGetValue((__bridge AXValueRef)position, kAXValueCGPointType, &out->origin) &&
        AXValueGetValue((__bridge AXValueRef)size, kAXValueCGSizeType, &out->size);
}

// Terminal emulators and code editors often report a tiny hidden textarea.
// Avoid relying on editable state alone and never inspect the text itself.
static bool visibleDraft(id field, id window) {
    CGRect fieldRect, windowRect;
    if (!frameOf(field, &fieldRect) || !frameOf(window, &windowRect)) return false;
    CGRect visible = CGRectIntersection(fieldRect, windowRect);
    if (CGRectIsNull(visible) || CGRectIsInfinite(visible) ||
        visible.size.width < 16 || visible.size.height < 12) return false;
    CGDirectDisplayID display;
    uint32_t count = 0;
    return CGGetDisplaysWithRect(visible, 1, &display, &count) == kCGErrorSuccess && count > 0;
}

static bool sameFocus(SFDraft *draft) {
    id app = CFBridgingRelease(AXUIElementCreateApplication(draft.pid));
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)app, 0.025);
    return [draft.window isEqual:attribute(app, kAXFocusedWindowAttribute)] &&
        [draft.element isEqual:attribute(app, kAXFocusedUIElementAttribute)];
}

static SFDraft *skipDraft(const char *reason) {
    if (getenv("SCRIBL_TIMINGS")) fprintf(stderr, "scribl-flow copy only (%s)\n", reason);
    return nil;
}

static SFDraft *focusedDraft(pid_t pid) {
    if (pid <= 0 || pid == getpid() || !AXIsProcessTrusted() || !focusedProcess(pid))
        return skipDraft("no verified front application");
    NSString *bundle = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier;
    if (!bundle.length) return skipDraft("missing app identity");
    for (NSString *name in @[@"terminal", @"iterm", @"ghostty", @"wezterm", @"alacritty",
                             @"kitty", @"dev.warp.", @"warp-terminal", @"hyperterm", @"com.microsoft.vscode",
                             @"com.todesktop.230313mzl4w4u92", @"com.cursor.", @"com.jetbrains.", @"dev.zed.",
                             @"com.apple.dt.xcode", @"com.sublimetext.", @"com.google.antigravity"]) {
        if ([bundle.lowercaseString containsString:name]) return skipDraft("excluded application");
    }
    id app = CFBridgingRelease(AXUIElementCreateApplication(pid));
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)app, 0.04);
    id window = attribute(app, kAXFocusedWindowAttribute);
    id field = attribute(app, kAXFocusedUIElementAttribute);
    if (!field || !window || CFGetTypeID((__bridge CFTypeRef)field) != AXUIElementGetTypeID())
        return skipDraft("unknown focused element");
    AXUIElementRef target = (__bridge AXUIElementRef)field;
    AXUIElementSetMessagingTimeout(target, 0.04);
    if (![attribute(field, kAXRoleAttribute) isEqual:(__bridge NSString *)kAXTextAreaRole] ||
        [attribute(field, kAXSubroleAttribute) isEqual:(__bridge NSString *)kAXSecureTextFieldSubrole])
        return skipDraft("unsupported input");
    if (![attribute(field, kAXFocusedAttribute) isEqual:@YES]) return skipDraft("field lost focus");
    CFTypeRef flag = NULL;
    AXError status = AXUIElementCopyAttributeValue(target, kAXEnabledAttribute, &flag);
    if (status == kAXErrorSuccess) {
        id enabled = CFBridgingRelease(flag);
        if (![enabled isEqual:@YES]) return skipDraft("disabled field");
    } else if (status == kAXErrorAttributeUnsupported) {
        // Some NSTextView providers omit AXEnabled entirely. Require a
        // writable selection in addition to the writable value below. A
        // timeout, missing value or explicit false can never use this path.
        Boolean editable = false;
        if (AXUIElementIsAttributeSettable(target, kAXSelectedTextAttribute, &editable)
            != kAXErrorSuccess || !editable) return skipDraft("selection not editable");
    } else {
        return skipDraft(status == kAXErrorNoValue ? "no enabled value" : "enabled check failed");
    }
    if (![attribute(field, kAXWindowAttribute) isEqual:window]) return skipDraft("field window mismatch");
    if (!visibleDraft(field, window)) return skipDraft("not visible");
    Boolean writable = false;
    if (AXUIElementIsAttributeSettable(target, kAXValueAttribute, &writable) != kAXErrorSuccess ||
        !writable || !focusedProcess(pid)) return skipDraft("writability not proven");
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

static uint32_t sf_modifiers(void) {
    CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
    return ((flags & kCGEventFlagMaskControl) ? 1 : 0) |
           ((flags & kCGEventFlagMaskShift) ? 2 : 0) |
           ((flags & kCGEventFlagMaskAlternate) ? 4 : 0) |
           ((flags & kCGEventFlagMaskCommand) ? 8 : 0);
}

// Find the active layout's Command-V key, including layouts that use an
// alternate map with Command held. An unknown mapping means copy only.
static CGKeyCode pasteKey(void) {
    TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
    if (!source) return UINT16_MAX;
    CFDataRef data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    CGKeyCode result = UINT16_MAX;
    if (data) {
        const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(data);
        for (CGKeyCode code = 0; code < 128; code++) {
            UInt32 dead = 0;
            UniCharCount length = 0;
            UniChar chars[4];
            OSStatus ok = UCKeyTranslate(layout, code, kUCKeyActionDown, cmdKey >> 8,
                LMGetKbdType(), kUCKeyTranslateNoDeadKeysMask, &dead, 4, &length, chars);
            if (ok == noErr && length == 1 && (chars[0] == 'v' || chars[0] == 'V')) {
                result = code;
                break;
            }
        }
    }
    CFRelease(source);
    return result;
}

bool sf_released(const char *binding) {
    @autoreleasepool {
        NSString *key = [[NSString stringWithUTF8String:binding] componentsSeparatedByString:@"+"].lastObject;
        CGEventSourceStateID session = kCGEventSourceStateCombinedSessionState;
        CGKeyCode trigger = physicalKey(key);
        return trigger != UINT16_MAX && sf_modifiers() == 0 &&
            !CGEventSourceKeyState(session, trigger) &&
            !CGEventSourceKeyState(session, kVK_Return) && !CGEventSourceKeyState(session, kVK_ANSI_KeypadEnter) &&
            !CGEventSourceButtonState(session, kCGMouseButtonLeft) &&
            !CGEventSourceButtonState(session, kCGMouseButtonCenter) &&
            !CGEventSourceButtonState(session, kCGMouseButtonRight);
    }
}

bool sf_paste(void *ptr, uint64_t sequence, const char *binding,
              uint64_t session, bool (*valid)(uint64_t)) {
    @autoreleasepool {
        SFDraft *original = (__bridge SFDraft *)ptr;
        if (!original || !sequence || !sf_released(binding)) return false;
        SFDraft *now = focusedDraft(original.pid);
        if (!now || ![original.element isEqual:now.element] || ![original.window isEqual:now.window]) return false;
        __block bool posted = false;
        void (^deliver)(void) = ^{
            CGKeyCode key = pasteKey();
            if (key == UINT16_MAX || CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, key)) return;
            CGEventRef down = CGEventCreateKeyboardEvent(NULL, key, true);
            CGEventRef up = CGEventCreateKeyboardEvent(NULL, key, false);
            if (down && up && sameFocus(original) && sf_foreground() == original.pid && sf_released(binding) &&
                NSPasteboard.generalPasteboard.changeCount == (NSInteger)sequence && valid(session)) {
                CGEventSetFlags(down, kCGEventFlagMaskCommand);
                CGEventSetFlags(up, kCGEventFlagMaskCommand);
                CGEventPostToPid(original.pid, down);
                CGEventPostToPid(original.pid, up);
                posted = true;
            }
            if (down) CFRelease(down);
            if (up) CFRelease(up);
        };
        if (NSThread.isMainThread) deliver(); else dispatch_sync(dispatch_get_main_queue(), deliver);
        return posted;
    }
}
