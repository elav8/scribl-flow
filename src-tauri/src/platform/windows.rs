use super::{windows_focus, Display, Frame};
use ::windows::{
    core::w,
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{
            DataExchange::*,
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
            Ole::CF_DIB,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};
use std::{ffi::c_void, io::Cursor, mem::size_of, ptr, thread, time::Duration};
use tauri::{Manager, WebviewWindow};

pub use windows_focus::Draft;

// Observe only our own top-level window. No hooks into other applications.
unsafe extern "system" fn changes(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_DISPLAYCHANGE
        || (msg == WM_POWERBROADCAST
            && matches!(
                w.0 as u32,
                PBT_APMSUSPEND
                    | PBT_APMRESUMECRITICAL
                    | PBT_APMRESUMEAUTOMATIC
                    | PBT_APMRESUMESUSPEND
            ))
    {
        crate::runtime::interrupted();
    }
    if msg == WM_NCDESTROY {
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(changes), id) };
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

pub fn listen_for_changes(window: &WebviewWindow) {
    if let Ok(hwnd) = window.hwnd() {
        // Registered once at setup on this window's thread.
        let _ = unsafe { SetWindowSubclass(hwnd, Some(changes), 1, 0) };
    }
}

fn cursor_monitor() -> Result<(POINT, RECT, Display), &'static str> {
    // Tauri's Windows manifest opts into per-monitor DPI awareness.
    unsafe {
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor).map_err(|_| "no cursor")?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("no display");
        }
        let (mut dx, mut dy) = (0, 0);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).map_err(|_| "no DPI")?;
        let bounds = info.rcMonitor;
        let display = Display {
            id: monitor.0 as usize as u32,
            x: bounds.left,
            y: bounds.top,
            width: (bounds.right - bounds.left) as u32,
            height: (bounds.bottom - bounds.top) as u32,
            scale: dx as f64 / 96.0,
        };
        display.len()?;
        Ok((cursor, info.rcWork, display))
    }
}

pub fn display() -> Result<Display, &'static str> {
    cursor_monitor().map(|(_, _, display)| display)
}

pub fn position(window: &WebviewWindow, display: Display) -> Result<(), &'static str> {
    let hwnd = window.hwnd().map_err(|_| "window unavailable")?;
    unsafe {
        // Cross a DPI boundary using a small rect wholly inside the new
        // monitor, then commit its physical dimensions after WM_DPICHANGED.
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            display.x,
            display.y,
            16,
            16,
            SWP_NOACTIVATE,
        )
        .map_err(|_| "monitor unavailable")?;
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            display.x,
            display.y,
            display.width as i32,
            display.height as i32,
            SWP_NOACTIVATE,
        )
        .map_err(|_| "position failed")
    }
}

fn popover_bounds(
    cursor: POINT,
    area: RECT,
    logical: (f64, f64),
    scale: f64,
) -> (i32, i32, i32, i32) {
    let w = (logical.0 * scale).round() as i32;
    let h = (logical.1 * scale).round() as i32;
    let x = (cursor.x - w / 2).min(area.right - w).max(area.left);
    let y = if cursor.y < area.top + (area.bottom - area.top) / 2 {
        area.top
    } else {
        (area.bottom - h).max(area.top)
    };
    (x, y, w, h)
}

pub fn preferences(window: &WebviewWindow) {
    let Ok((cursor, area, display)) = cursor_monitor() else {
        return;
    };
    let Ok(hwnd) = window.hwnd() else { return };
    // The previous window size is in pixels of its old monitor. Use the
    // configured logical size on the destination, including its work area.
    let Some(spec) = window
        .config()
        .app
        .windows
        .iter()
        .find(|s| s.label == window.label())
    else {
        return;
    };
    let (x, y, w, h) = popover_bounds(cursor, area, (spec.width, spec.height), display.scale);
    unsafe {
        if GetDpiForWindow(hwnd) as f64 != display.scale * 96.0 {
            // Let Windows dispatch WM_DPICHANGED before setting final bounds.
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                area.left,
                area.top,
                w,
                h,
                SWP_NOACTIVATE,
            );
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
    }
}

pub fn flush_settings() {
    // Allow the compositor to draw the just-hidden settings panel's
    // replacement before BitBlt. The normal hotkey path never waits here.
    let _ = unsafe { DwmFlush() };
}

fn header(w: u32, h: u32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w as i32,
        biHeight: -(h as i32), // top-down
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    }
}

pub fn capture(display: Display) -> Frame {
    let len = display.len()?;
    // A single blit happens before showing the overlay. Never sample a hidden
    // display later on a timer or read the clipboard to obtain screen content.
    unsafe {
        let desktop = GetDC(None);
        if desktop.is_invalid() {
            return Err("desktop unavailable");
        }
        let mem = CreateCompatibleDC(Some(desktop));
        let mut bits: *mut c_void = ptr::null_mut();
        let info = BITMAPINFO {
            bmiHeader: header(display.width, display.height),
            ..Default::default()
        };
        let bitmap = CreateDIBSection(Some(desktop), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let mut frame = Err("capture failed");
        if let Ok(bitmap) = bitmap {
            if !mem.is_invalid() && !bits.is_null() {
                let previous = SelectObject(mem, bitmap.into());
                if !previous.is_invalid() {
                    let result = BitBlt(
                        mem,
                        0,
                        0,
                        display.width as i32,
                        display.height as i32,
                        Some(desktop),
                        display.x,
                        display.y,
                        SRCCOPY | CAPTUREBLT,
                    );
                    if result.is_ok() && GdiFlush().as_bool() {
                        frame = Ok(std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec());
                    }
                    let _ = SelectObject(mem, previous);
                }
            }
            let _ = DeleteObject(bitmap.into());
        }
        if !mem.is_invalid() {
            let _ = DeleteDC(mem);
        }
        ReleaseDC(None, desktop);
        frame
    }
}

pub fn captured_to_rgba(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
}

pub fn request_capture() {}
// RegisterHotKey is the authority for available chords on Windows.
pub fn reserved(_shortcut: &str) -> bool {
    false
}
pub fn paste_access() -> bool {
    true
}
pub type Origin = (isize, u32);
pub fn foreground() -> Origin {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (hwnd.0 as isize, pid)
    }
}

pub fn restore((handle, pid): Origin) {
    let current = foreground();
    if handle == 0 || pid == 0 || (current.0 != 0 && current.1 != std::process::id()) {
        return;
    }
    let hwnd = HWND(handle as *mut _);
    let mut check = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut check));
        if check == pid {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn modifiers() -> u32 {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) < 0 };
    u32::from(down(VK_CONTROL))
        | (u32::from(down(VK_SHIFT)) << 1)
        | (u32::from(down(VK_MENU)) << 2)
        | (u32::from(down(VK_LWIN) || down(VK_RWIN)) << 3)
}

pub fn draft(origin: Origin) -> Option<Draft> {
    if origin.1 == std::process::id() || origin != foreground() {
        return None;
    }
    let result = windows_focus::current()?;
    (foreground() == origin).then_some(result)
}
pub fn app_or_unfocused(origin: Origin) -> bool {
    origin.0 == 0 || origin.1 == std::process::id()
}
fn trigger_down(binding: &str) -> bool {
    let trigger = match binding.rsplit('+').next() {
        Some("Space") => VK_SPACE,
        Some(code) if code.starts_with("Key") || code.starts_with("Digit") => {
            VIRTUAL_KEY(u16::from(*code.as_bytes().last().expect("validated key")))
        }
        _ => return false,
    };
    unsafe { GetAsyncKeyState(trigger.0.into()) < 0 }
}
pub fn released(binding: &str) -> bool {
    !trigger_down(binding)
        && modifiers() == 0
        && ![
            VK_LBUTTON,
            VK_RBUTTON,
            VK_MBUTTON,
            VK_XBUTTON1,
            VK_XBUTTON2,
            VK_V,
            VK_RETURN,
        ]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0.into()) < 0 })
}
pub fn paste(draft: &Draft, sequence: u64, binding: &str, id: u64) -> bool {
    windows_focus::paste_if_unchanged(draft, sequence as u32, binding, id)
}

// Prepare the PNG and bitmap before opening or replacing the user's clipboard.
struct Block(HGLOBAL);
impl Block {
    fn new(bytes: &[u8]) -> Result<Self, &'static str> {
        unsafe {
            let block =
                Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|_| "allocation failed")?);
            let dest = GlobalLock(block.0);
            if dest.is_null() {
                return Err("allocation failed");
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), dest.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }

    fn publish(self, format: u32) -> bool {
        if unsafe { SetClipboardData(format, Some(HANDLE(self.0 .0))) }.is_err() {
            return false;
        }
        std::mem::forget(self); // ownership transferred to Windows
        true
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

fn dib(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| "invalid image")?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("invalid size")?];
    let out = reader.next_frame(&mut buf).map_err(|_| "invalid image")?;
    let channels = match out.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        _ => return Err("invalid color format"),
    };
    // Traditional Windows clipboard consumers expect an opaque, bottom-up
    // DIB with four-byte row alignment. Keep the unmodified PNG alongside it.
    let width = out.width as usize;
    let stride = (width * 3).next_multiple_of(4);
    let len = stride * out.height as usize;
    let header = BITMAPINFOHEADER {
        biHeight: out.height as i32,
        biBitCount: 24,
        biSizeImage: len as u32,
        ..header(out.width, out.height)
    };
    let offset = size_of::<BITMAPINFOHEADER>();
    let mut result = vec![0; offset + len];
    // BITMAPINFOHEADER has no padding and Windows stores little-endian fields.
    result[..offset].copy_from_slice(unsafe {
        std::slice::from_raw_parts((&header as *const BITMAPINFOHEADER).cast::<u8>(), offset)
    });
    for (src, dst) in buf[..out.buffer_size()]
        .chunks_exact(width * channels)
        .rev()
        .zip(result[offset..].chunks_exact_mut(stride))
    {
        for (a, b) in src.chunks_exact(channels).zip(dst.as_chunks_mut::<3>().0) {
            b.copy_from_slice(&[a[2], a[1], a[0]]);
        }
    }
    Ok(result)
}

pub fn copy_png(bytes: &[u8], window: &WebviewWindow) -> Result<u64, &'static str> {
    let hwnd = window.hwnd().map_err(|_| "window unavailable")?;
    let png = Block::new(bytes)?;
    let bitmap = Block::new(&dib(bytes)?)?;
    unsafe {
        let format = RegisterClipboardFormatW(w!("PNG"));
        if format == 0 {
            return Err("PNG unavailable");
        }
        for _ in 0..6 {
            if OpenClipboard(Some(hwnd)).is_ok() {
                let result = EmptyClipboard().is_ok()
                    && (png.publish(format) | bitmap.publish(CF_DIB.0 as u32));
                CloseClipboard().map_err(|_| "could not close clipboard")?;
                // Closing the clipboard finalizes Windows' synthesized formats.
                // Bind delivery to the committed sequence, and never accept one
                // belonging to another writer that raced us after the close.
                let sequence = GetClipboardSequenceNumber();
                let owned = GetClipboardOwner().ok() == Some(hwnd);
                return result
                    .then_some(if owned { sequence as u64 } else { 0 })
                    .ok_or("copy failed");
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
    Err("clipboard busy")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popover_uses_target_scale_and_stays_above_the_taskbar() {
        let size = (360.0, 418.0);
        let left = RECT {
            left: -1920,
            top: -160,
            right: 0,
            bottom: 860,
        };
        assert_eq!(
            popover_bounds(POINT { x: -10, y: 880 }, left, size, 1.5),
            (-540, 233, 540, 627)
        );
        let main = RECT {
            left: 0,
            top: 32,
            right: 1440,
            bottom: 900,
        };
        assert_eq!(
            popover_bounds(POINT { x: 3, y: 15 }, main, size, 1.0),
            (0, 32, 360, 418)
        );
        assert_eq!(
            popover_bounds(POINT { x: 720, y: 890 }, main, size, 1.25),
            (495, 377, 450, 523)
        );
    }

    #[test]
    fn png_to_dib_preserves_color_and_row_order() {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[3, 56, 78, 255, 29, 65, 90, 255])
            .unwrap();
        let bmp = dib(&bytes).unwrap();
        assert_eq!(&bmp[8..12], &2i32.to_le_bytes());
        assert_eq!(&bmp[14..16], &24u16.to_le_bytes());
        assert_eq!(&bmp[20..24], &8u32.to_le_bytes());
        // DIB row zero is the bottom row. Each 3-byte row has 1 padding byte.
        assert_eq!(&bmp[40..], &[90, 65, 29, 0, 78, 56, 3, 0]);
        assert_eq!(bmp.len(), 48);
    }
}
