//! Explicit draft identities, never text. UI Automation reads run on workers.
//! An unknown provider, incomplete identity or a lost foreground always means copy only.
use super::windows::{foreground, released, Origin};
use ::windows::{
    core::{IUnknown, Interface},
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_MULTITHREADED, SAFEARRAY,
            },
            DataExchange::GetClipboardSequenceNumber,
            Ole::{
                SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
                SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayGetVartype,
            },
            Variant::{VT_I4, VT_INT},
        },
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
use std::mem::size_of;

#[derive(Debug, PartialEq, Eq)]
pub struct Draft {
    origin: Origin,
    focus: isize,
    element_pid: u32,
    control: Control,
}

#[derive(Debug, PartialEq, Eq)]
enum Control {
    RichEdit { thread: u32, class: String },
    Browser { runtime_id: Vec<i32> },
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

struct Array(*mut SAFEARRAY);
impl Drop for Array {
    fn drop(&mut self) {
        unsafe {
            let _ = SafeArrayDestroy(self.0);
        }
    }
}

fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    unsafe {
        let raw = element.GetRuntimeId().ok()?;
        if raw.is_null() {
            return None;
        }
        let array = Array(raw);
        if SafeArrayGetDim(array.0) != 1 || SafeArrayGetElemsize(array.0) != 4 {
            return None;
        }
        let kind = SafeArrayGetVartype(array.0).ok()?;
        if kind != VT_I4 && kind != VT_INT {
            return None;
        }
        let low = SafeArrayGetLBound(array.0, 1).ok()?;
        let high = SafeArrayGetUBound(array.0, 1).ok()?;
        if !(2..=64).contains(&(i64::from(high) - i64::from(low) + 1)) {
            return None;
        }
        let mut ids = Vec::new();
        for idx in low..=high {
            let mut value: i32 = 0;
            SafeArrayGetElement(array.0, &idx, std::ptr::addr_of_mut!(value).cast()).ok()?;
            ids.push(value);
        }
        ids.iter().any(|&n| n != 0).then_some(ids)
    }
}

fn focused_hwnd(origin: Origin) -> Option<HWND> {
    let root = HWND(origin.0 as *mut _);
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(root, Some(&mut pid));
        if thread == 0 || pid == 0 || pid != origin.1 || pid == std::process::id() {
            return None;
        }
        GetGUIThreadInfo(thread, &mut info).ok()?;
        if info.hwndActive != root
            || info.hwndFocus.is_invalid()
            || info.flags.0
                & (GUI_INMENUMODE.0 | GUI_INMOVESIZE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0)
                != 0
            || GetAncestor(info.hwndFocus, GA_ROOT) != root
            || !IsWindowEnabled(info.hwndFocus).as_bool()
            || !IsWindowVisible(info.hwndFocus).as_bool()
            || IsIconic(root).as_bool()
        {
            return None;
        }
        Some(info.hwndFocus)
    }
}

fn class(hwnd: HWND) -> Option<String> {
    let mut name = [0; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut name) };
    if n <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&name[..n as usize]).to_ascii_lowercase())
}

fn rich_edit(class: &str, style: u32) -> bool {
    const MULTILINE: u32 = 4;
    const PASSWORD: u32 = 0x20;
    const READONLY: u32 = 0x800;
    let rich = matches!(
        class,
        "richedit" | "richedit20a" | "richedit20w" | "richedit50w" | "richedit60w"
    ) || class.starts_with("windowsforms10.richedit");
    rich && style & (MULTILINE | PASSWORD | READONLY) == MULTILINE
}

fn web_draft(host: &str, role: &str, props: &str) -> bool {
    if !host.starts_with("chrome_widgetwin_")
        || !role.eq_ignore_ascii_case("textbox")
        || props.contains('\\')
    {
        return false;
    }
    let mut multiline = false;
    for item in props.split(';') {
        if let Some((name, value)) = item.split_once('=') {
            match name.trim().to_ascii_lowercase().as_str() {
                "multiline" if value.trim().eq_ignore_ascii_case("true") => multiline = true,
                "multiline" => return false,
                "readonly" if !value.trim().eq_ignore_ascii_case("false") => return false,
                _ => {}
            }
        }
    }
    multiline
}

fn message(hwnd: HWND, msg: u32) -> Option<usize> {
    let mut result = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            100,
            Some(&mut result),
        )
    };
    (ok.0 != 0).then_some(result)
}

// A native Rich Edit has a dedicated child HWND. Match the control, host,
// thread and class at both ends without waiting for a UI Automation provider.
fn native(origin: Origin, hwnd: HWND, class: String) -> Option<Draft> {
    const EM_GETPASSWORDCHAR: u32 = 0x00d2;
    let mut pid = 0;
    let mut bounds = RECT::default();
    let thread = unsafe {
        GetWindowRect(hwnd, &mut bounds).ok()?;
        GetWindowThreadProcessId(hwnd, Some(&mut pid))
    };
    if thread == 0
        || pid != origin.1
        || bounds.right.saturating_sub(bounds.left) < 16
        || bounds.bottom.saturating_sub(bounds.top) < 12
        || message(hwnd, EM_GETPASSWORDCHAR)? != 0
        || focused_hwnd(origin)? != hwnd
        || foreground() != origin
    {
        return None;
    }
    Some(Draft {
        origin,
        focus: hwnd.0 as isize,
        element_pid: pid,
        control: Control::RichEdit { thread, class },
    })
}

fn trace(stage: &str) {
    if std::env::var_os("SCRIBL_TIMINGS").is_some() {
        eprintln!("scribl-flow {stage}");
    }
}

pub fn current() -> Option<Draft> {
    let origin = foreground();
    let focus = focused_hwnd(origin)?;
    let root = HWND(origin.0 as *mut _);
    let name = class(focus)?;
    if rich_edit(&name, unsafe { GetWindowLongW(focus, GWL_STYLE) } as u32) {
        return native(origin, focus, name);
    }
    let host = class(root)?;
    if !host.starts_with("chrome_widgetwin_") {
        return None;
    }
    trace("checking web draft");
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _com = ComGuard;
        let uia: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None::<&IUnknown>, CLSCTX_INPROC_SERVER).ok()?;
        uia.SetConnectionTimeout(150).ok()?;
        uia.SetTransactionTimeout(150).ok()?;
        trace("checking web focus");
        let element = uia.GetFocusedElement().ok()?;
        let control = element.CurrentControlType().ok()?;
        if (control != UIA_EditControlTypeId && control != UIA_DocumentControlTypeId)
            || !element.CurrentIsEnabled().ok()?.as_bool()
            || !element.CurrentHasKeyboardFocus().ok()?.as_bool()
            || element.CurrentIsOffscreen().ok()?.as_bool()
            || element.CurrentIsPassword().ok()?.as_bool()
        {
            return None;
        }
        trace("checking web geometry");
        let element_pid = u32::try_from(element.CurrentProcessId().ok()?).ok()?;
        let rect = element.CurrentBoundingRectangle().ok()?;
        if element_pid != origin.1
            || rect.right.saturating_sub(rect.left) < 16
            || rect.bottom.saturating_sub(rect.top) < 12
        {
            return None;
        }
        trace("checking web identity");
        let id = runtime_id(&element)?;
        let handle = element.CurrentNativeWindowHandle().ok()?;
        trace("checking multiline role");
        if !web_draft(
            &host,
            &element.CurrentAriaRole().ok()?.to_string(),
            &element.CurrentAriaProperties().ok()?.to_string(),
        ) {
            return None;
        }
        trace("checking distinct web element");
        if handle == root
            || handle == focus
            || id == runtime_id(&uia.ElementFromHandle(focus).ok()?)?
        {
            return None;
        }
        trace("checking web writability");
        // Require positive proof of writability on the focused web element itself.
        if let Ok(pattern) = element.GetCurrentPattern(UIA_ValuePatternId) {
            if pattern
                .cast::<IUIAutomationValuePattern>()
                .ok()?
                .CurrentIsReadOnly()
                .ok()?
                .as_bool()
            {
                return None;
            }
        } else {
            let text: IUIAutomationTextPattern = element
                .GetCurrentPattern(UIA_TextPatternId)
                .ok()?
                .cast()
                .ok()?;
            let readonly = text
                .DocumentRange()
                .ok()?
                .GetAttributeValue(UIA_IsReadOnlyAttributeId)
                .ok()?;
            if bool::try_from(&readonly).ok()? {
                return None;
            }
        }
        trace("rechecking web window");
        if focused_hwnd(origin)? != focus || foreground() != origin {
            return None;
        }
        Some(Draft {
            origin,
            focus: focus.0 as isize,
            element_pid,
            control: Control::Browser { runtime_id: id },
        })
    }
}

fn ready(draft: &Draft, sequence: u32, binding: &str) -> bool {
    let reason = if sequence == 0 || unsafe { GetClipboardSequenceNumber() } != sequence {
        "clipboard changed"
    } else if foreground() != draft.origin
        || focused_hwnd(draft.origin).is_none_or(|w| w.0 as isize != draft.focus)
    {
        "changed control"
    } else if !released(binding) {
        "key still held"
    } else {
        return true;
    };
    if std::env::var_os("SCRIBL_TIMINGS").is_some() {
        eprintln!("scribl-flow copy only ({reason})");
    }
    false
}

pub fn paste_if_unchanged(draft: &Draft, sequence: u32, binding: &str, id: u64) -> bool {
    if !ready(draft, sequence, binding) || current().as_ref() != Some(draft) {
        return false;
    }
    if matches!(draft.control, Control::RichEdit { .. }) {
        // Address only the verified control. Never redirect to another foreground window.
        return ready(draft, sequence, binding)
            && crate::runtime::can_paste(id)
            && message(HWND(draft.focus as *mut _), WM_PASTE).is_some();
    }
    let key = |w_vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: w_vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [
        key(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        key(VK_V, KEYBD_EVENT_FLAGS(0)),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    ready(draft, sequence, binding)
        && crate::runtime::can_paste(id)
        && unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == 4 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_writable_multiline_rich_edit() {
        assert!(rich_edit("richedit50w", 4));
        assert!(!rich_edit("richedit50w", 4 | 0x20));
        assert!(!rich_edit("richedit50w", 4 | 0x800));
        assert!(!rich_edit("edit", 4));
        assert!(!rich_edit("consolewindowclass", 4));
    }

    #[test]
    fn rejects_address_bar_terminal_and_ambiguous_aria() {
        let host = "chrome_widgetwin_1";
        assert!(web_draft(host, "textbox", "multiline=true;readonly=false"));
        for props in [
            "",
            "multiline=false",
            "multiline=true;readonly=true",
            "multiline=true;multiline=false",
        ] {
            assert!(!web_draft(host, "textbox", props));
        }
        assert!(!web_draft(
            "consolewindowclass",
            "textbox",
            "multiline=true"
        ));
        assert!(!web_draft(host, "document", "multiline=true"));
    }
}
