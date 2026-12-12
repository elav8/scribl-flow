use super::{Display, Frame};
use std::{ffi::c_void, ptr::NonNull};
use tauri::WebviewWindow;

unsafe extern "C" {
    fn sf_display(display: *mut Display) -> bool;
    fn sf_listen_for_changes(changed: extern "C" fn());
    fn sf_position(handle: *mut c_void, display: Display) -> bool;
    fn sf_preferences(handle: *mut c_void);
    fn sf_capture(display: Display, pixels: *mut u8) -> i32;
    fn sf_request_capture();
    fn sf_reserved(binding: *const std::ffi::c_char) -> bool;
    fn sf_paste_access() -> bool;
    fn sf_request_paste();
    fn sf_foreground() -> i32;
    fn sf_restore(pid: i32);
    fn sf_copy_png(bytes: *const u8, size: usize) -> u64;
    fn sf_draft(pid: i32) -> *mut c_void;
    fn sf_release_draft(ptr: *mut c_void);
    fn sf_released(binding: *const std::ffi::c_char) -> bool;
    fn sf_paste(
        ptr: *mut c_void,
        sequence: u64,
        binding: *const std::ffi::c_char,
        id: u64,
        valid: extern "C" fn(u64) -> bool,
    ) -> bool;
}

pub fn listen_for_changes(_window: &WebviewWindow) {
    // Registration lasts for this process. The callback holds no borrowed data.
    unsafe { sf_listen_for_changes(crate::runtime::interrupted) };
}

pub fn display() -> Result<Display, &'static str> {
    let mut display = Display::default();
    // SAFETY: all AppKit window and screen operations run on the main thread.
    if !unsafe { sf_display(&mut display) } {
        return Err("no display");
    }
    display.len()?;
    Ok(display)
}

pub fn position(window: &WebviewWindow, display: Display) -> Result<(), &'static str> {
    let handle = window.ns_window().map_err(|_| "window unavailable")?;
    unsafe { sf_position(handle, display) }
        .then_some(())
        .ok_or("display changed")
}

pub fn preferences(window: &WebviewWindow) {
    if let Ok(handle) = window.ns_window() {
        unsafe { sf_preferences(handle) };
    }
}

pub fn capture(display: Display) -> Frame {
    let mut pixels = vec![0; display.len()?];
    // SAFETY: sf_capture copies exactly width * height * 4 bytes before returning.
    match unsafe { sf_capture(display, pixels.as_mut_ptr()) } {
        0 => Ok(pixels),
        1 => Err("denied"),
        _ => Err("unavailable"),
    }
}

pub fn request_capture() {
    unsafe { sf_request_capture() }
}
pub fn reserved(shortcut: &str) -> bool {
    std::ffi::CString::new(shortcut)
        .map(|s| unsafe { sf_reserved(s.as_ptr()) })
        .unwrap_or(true)
}

pub fn paste_access() -> bool {
    unsafe { sf_paste_access() }
}
pub fn request_paste() {
    unsafe { sf_request_paste() }
}

pub type Origin = i32;
pub fn foreground() -> Origin {
    unsafe { sf_foreground() }
}
pub fn restore(pid: Origin) {
    unsafe { sf_restore(pid) }
}

pub struct Draft(NonNull<c_void>);
// SAFETY: a retained, immutable SFDraft owns thread-safe AX references. Ownership
// transfers once to a paste worker and is never shared or accessed after Drop.
unsafe impl Send for Draft {}
impl Drop for Draft {
    fn drop(&mut self) {
        unsafe { sf_release_draft(self.0.as_ptr()) }
    }
}

pub fn draft(origin: Origin) -> Option<Draft> {
    NonNull::new(unsafe { sf_draft(origin) }).map(Draft)
}
pub fn released(binding: &str) -> bool {
    std::ffi::CString::new(binding).is_ok_and(|s| unsafe { sf_released(s.as_ptr()) })
}
pub fn app_or_unfocused(origin: Origin) -> bool {
    origin == 0 || origin as u32 == std::process::id()
}
pub fn paste(draft: &Draft, sequence: u64, binding: &str, id: u64) -> bool {
    std::ffi::CString::new(binding).is_ok_and(|s| unsafe {
        sf_paste(
            draft.0.as_ptr(),
            sequence,
            s.as_ptr(),
            id,
            crate::runtime::can_paste,
        )
    })
}
pub fn copy_png(bytes: &[u8], _window: &WebviewWindow) -> Result<u64, &'static str> {
    // NSData takes an owned copy. The return value is the pasteboard's change count.
    let seq = unsafe { sf_copy_png(bytes.as_ptr(), bytes.len()) };
    (seq != 0).then_some(seq).ok_or("clipboard unavailable")
}
