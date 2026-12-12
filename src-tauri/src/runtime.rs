use crate::{
    platform::{self, Display, Draft, Frame, Origin},
    preferences::{Config, Patch, Settings},
    session::{Effect, Id, Session},
};
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    ipc::{InvokeBody, Request, Response},
    AppHandle, Emitter, Manager, WebviewWindow,
};
use tauri_plugin_global_shortcut::{Shortcut, ShortcutState};

type Cmd<T = ()> = Result<T, &'static str>;

// Local opt-in timings only. Never log screen pixels, window names or text.
fn timing(label: &str, start: Instant) {
    if std::env::var_os("SCRIBL_TIMINGS").is_some() {
        eprintln!(
            "scribl-flow {label} {:.2} ms",
            start.elapsed().as_secs_f64() * 1_000.0
        );
    }
}

struct Sheet {
    id: Id,
    desktop: u64,
    started: Instant,
    finishing: Option<Instant>,
    origin: Origin,
    draft: Option<Draft>,
    screen: Display,
    pixels: Option<mpsc::Receiver<Frame>>,
    focused: bool,
}

#[derive(Default)]
pub struct Runtime {
    config: Config,
    session: Session,
    sheet: Option<Sheet>,
    recording: bool,
    ready: bool,
    pending_draw: bool,
}

pub type Shared = Mutex<Runtime>;

fn lock(app: &AppHandle) -> MutexGuard<'_, Runtime> {
    app.state::<Shared>().inner().lock().expect("session lock")
}

fn main_thread(app: &AppHandle, action: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || action(&handle));
}

fn window(app: &AppHandle, label: &str) -> WebviewWindow {
    app.get_webview_window(label)
        .expect("configured desktop window")
}

fn from(view: &WebviewWindow, expected: &str) -> Cmd {
    (view.label() == expected)
        .then_some(())
        .ok_or("wrong window")
}

fn emit(app: &AppHandle, id: Id, action: &str) {
    let _ = app.emit_to("overlay", "gesture", json!({ "id":id, "action":action }));
}

// Screen coordinates and delayed paste requests are valid for one desktop
// configuration only. Discard them on sleep, user switch or display changes.
static DESKTOP: AtomicU64 = AtomicU64::new(0);
static HOST: OnceLock<AppHandle> = OnceLock::new();

fn paste_allowed(state: &Runtime, id: Id) -> bool {
    state.config.prefs.paste
        && state
            .session
            .can_paste(id, DESKTOP.load(Ordering::SeqCst), Instant::now())
}

// Recheck after querying the OS provider, directly before the single native
// paste attempt. An unresponsive provider must not extend the paste window.
pub extern "C" fn can_paste(id: Id) -> bool {
    let Some(shared) = HOST.get().and_then(|app| app.try_state::<Shared>()) else {
        return false;
    };
    let Ok(state) = shared.try_lock() else {
        return false;
    };
    paste_allowed(&state, id)
}

pub extern "C" fn interrupted() {
    DESKTOP.fetch_add(1, Ordering::SeqCst);
    if let Some(app) = HOST.get() {
        // Never lock the runtime or manipulate windows inside a native callback.
        tauri::async_runtime::spawn(async move {
            main_thread(app, |app| {
                let stale = {
                    let mut state = lock(app);
                    // Sleep can swallow the original key-up.
                    state.session.release();
                    state
                        .sheet
                        .as_ref()
                        .filter(|s| s.desktop != DESKTOP.load(Ordering::SeqCst))
                        .map(|s| s.id)
                };
                if let Some(id) = stale {
                    cancel(app, id, false);
                }
            });
        });
    }
}

pub fn initialize(app: &AppHandle) {
    let _ = HOST.set(app.clone());
    platform::listen_for_changes(&window(app, "overlay"));
    let config = Config::load(app);
    let unbound = config.bound.is_none();
    lock(app).config = config;
    if std::env::args_os().skip(1).any(|s| s == "--draw") {
        start_drawing(app);
    } else if unbound {
        show_settings(app);
    }
}

pub fn show_settings(app: &AppHandle) {
    lock(app).session.revoke_paste();
    if let Some(id) = lock_current(app) {
        cancel(app, id, false);
    }
    let prefs = window(app, "settings");
    let settings = lock(app).config.current_settings(app);
    let _ = prefs.emit_to("settings", "settings-changed", settings);
    platform::preferences(&prefs);
    let _ = prefs.show();
    let _ = prefs.set_focus();
}

fn lock_current(app: &AppHandle) -> Option<Id> {
    lock(app).session.current()
}

pub fn close_settings(app: &AppHandle) {
    lock(app).recording = false;
    let _ = window(app, "settings").hide();
}

#[tauri::command]
pub fn hide_settings(app: AppHandle, window: WebviewWindow) -> Cmd {
    from(&window, "settings")?;
    close_settings(&app);
    Ok(())
}

#[tauri::command]
pub fn get_settings(app: AppHandle, window: WebviewWindow) -> Cmd<Settings> {
    from(&window, "settings")?;
    Ok(lock(&app).config.current_settings(&app))
}

#[tauri::command]
pub fn recording(app: AppHandle, window: WebviewWindow, enabled: bool) -> Cmd {
    from(&window, "settings")?;
    lock(&app).recording = enabled && window.is_focused().unwrap_or(false);
    Ok(())
}

#[tauri::command]
pub fn configure(app: AppHandle, window: WebviewWindow, patch: Patch) -> Cmd<Settings> {
    let mut state = lock(&app);
    if window.label() != "settings"
        && !(window.label() == "overlay" && state.session.drawing() && patch.marker_only())
    {
        return Err("invalid preferences");
    }
    let previous = state.config.bound;
    let result = state.config.change(&app, patch)?;
    state.session.revoke_paste();
    if state.config.bound != previous {
        state.session.release();
    }
    Ok(result)
}

#[tauri::command]
pub fn overlay_ready(app: AppHandle, window: WebviewWindow) -> Cmd {
    from(&window, "overlay")?;
    let pending = {
        let mut state = lock(&app);
        state.ready = true;
        std::mem::take(&mut state.pending_draw)
    };
    if pending {
        main_thread(&app, start_drawing);
    }
    Ok(())
}

#[tauri::command]
pub fn draw_now(app: AppHandle, window: WebviewWindow) -> Cmd {
    from(&window, "settings")?;
    main_thread(&app, start_drawing);
    Ok(())
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn request_paste_access(app: AppHandle, window: WebviewWindow) -> Cmd {
    from(&window, "settings")?;
    main_thread(&app, |_| platform::request_paste());
    Ok(())
}

#[tauri::command]
pub fn request_capture_access(app: AppHandle, window: WebviewWindow) -> Cmd {
    from(&window, "overlay")?;
    main_thread(&app, |_| platform::request_capture());
    Ok(())
}

#[tauri::command]
pub async fn snapshot(app: AppHandle, window: WebviewWindow, id: Id) -> Cmd<Response> {
    from(&window, "overlay")?;

    let (pixels, screen, started) = {
        let mut state = lock(&app);
        let sheet = state
            .sheet
            .as_mut()
            .filter(|s| s.id == id)
            .ok_or("no frame")?;
        (
            sheet.pixels.take().ok_or("consumed")?,
            sheet.screen,
            sheet.started,
        )
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mut rgba = pixels
            .recv_timeout(Duration::from_secs(4))
            .map_err(|_| "frame expired")??;
        if lock_current(&app) != Some(id) {
            return Err("expired");
        }
        #[cfg(windows)]
        platform::captured_to_rgba(&mut rgba);
        timing("capture", started);
        let objects = crate::crop::detect(screen.width, screen.height, &rgba);
        timing("bounds ready", started);
        if lock_current(&app) != Some(id) {
            return Err("expired");
        }
        // Transport bounds and pixels in one response. There is no separate
        // event that can overtake a release or be lost while the window wakes.
        rgba.reserve_exact(objects.len() * 16);
        for value in objects.into_iter().flatten() {
            rgba.extend_from_slice(&value.to_le_bytes());
        }
        Ok(Response::new(rgba))
    })
    .await
    .map_err(|_| "capture failed")?
}

fn frame(screen: Display) -> mpsc::Receiver<Frame> {
    let (sender, receiver) = mpsc::channel();
    // Windows must finish the blit before we show the ink. ScreenCaptureKit
    // filters out our entire process, so it can take its snapshot concurrently.
    #[cfg(windows)]
    let _ = sender.send(platform::capture(screen));
    #[cfg(target_os = "macos")]
    thread::spawn(move || {
        let _ = sender.send(platform::capture(screen));
    });
    receiver
}

fn begin(app: &AppHandle, id: Id) -> Cmd {
    let started = Instant::now();
    let desktop = DESKTOP.load(Ordering::SeqCst);
    let screen = platform::display()?;
    let origin = platform::foreground();
    let prefs = lock(app).config.prefs.clone();
    let overlay = window(app, "overlay");
    let (sender, receiver) = mpsc::channel();
    let inspect = prefs.paste && platform::paste_access();
    if inspect {
        // Never block a shortcut indefinitely waiting for an accessibility provider.
        thread::spawn(move || {
            let _ = sender.send(platform::draft(origin));
        });
    }
    #[cfg(windows)]
    let settings_visible = window(app, "settings").is_visible().unwrap_or(true);
    close_settings(app);
    platform::position(&overlay, screen)?;
    #[cfg(windows)]
    if settings_visible {
        platform::flush_settings();
    }
    // Overlap capture with the accessibility check.
    let pixels = frame(screen);
    let draft = if inspect {
        receiver
            .recv_timeout(Duration::from_millis(60).saturating_sub(started.elapsed()))
            .ok()
            .flatten()
    } else {
        None
    };
    if inspect {
        timing(
            if draft.is_some() {
                "draft verified"
            } else {
                "no matching draft"
            },
            started,
        );
    }
    // The view can request this frame only once.
    if desktop != DESKTOP.load(Ordering::SeqCst) {
        return Err("display changed");
    }
    lock(app).sheet = Some(Sheet {
        id,
        desktop,
        started,
        finishing: None,
        origin,
        draft,
        screen,
        pixels: Some(pixels),
        focused: false,
    });
    app.emit_to("overlay", "gesture", json!({
        "action":"start", "id":id, "width":screen.width, "height":screen.height, "scale":screen.scale,
        "prefs":prefs, "mac":cfg!(target_os="macos"), "blank":false
    })).map_err(|_| "renderer unavailable")?;
    Ok(())
}

// Do not put an inert webview between a click and the user's document.
#[tauri::command]
pub fn present(app: AppHandle, window: WebviewWindow, id: Id) -> Cmd {
    from(&window, "overlay")?;
    main_thread(&app, move |app| {
        if lock_current(app) != Some(id) {
            return;
        }
        if window.show().and_then(|_| window.set_focus()).is_err() {
            cancel(app, id, true);
            return;
        }
        // A successful focus request isn't proof the OS granted it. Never
        // leave an overlay above a draft that still receives keyboard input.
        let app = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            main_thread(&app, move |app| {
                if lock_current(app) == Some(id) && !window.is_focused().unwrap_or(false) {
                    cancel(app, id, false);
                }
            });
        });
    });
    Ok(())
}

pub fn start_drawing(app: &AppHandle) {
    let id = {
        let mut state = lock(app);
        if !state.ready {
            state.pending_draw = true;
            return;
        }
        state.session.draw()
    };
    if let Some(id) = id {
        if begin(app, id).is_err() {
            cancel(app, id, true);
        }
    }
}

fn effect(app: &AppHandle, event: Option<Effect>) {
    match event {
        Some(Effect::Start(id)) => {
            if begin(app, id).is_err() {
                cancel(app, id, true);
            }
        }
        Some(Effect::Finish(id)) => {
            let Some(attempt) = lock(app).session.export_attempt(id) else {
                return;
            };
            if let Some(sheet) = lock(app).sheet.as_mut().filter(|s| s.id == id) {
                sheet.finishing = Some(Instant::now());
            }
            emit(app, id, "finish");
            let app = app.clone();
            // A crashed or unresponsive renderer must never trap the desktop.
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(6));
                main_thread(&app, move |app| {
                    if lock(app).session.export_attempt(id) == Some(attempt) {
                        cancel(app, id, true);
                    }
                });
            });
        }
        None => {}
    }
}

pub fn shortcut(app: &AppHandle, key: &Shortcut, event: ShortcutState) {
    let key = *key;
    main_thread(app, move |app| {
        let mut state = lock(app);
        if state.config.bound != Some(key) || !state.ready {
            return;
        }
        if event == ShortcutState::Released {
            state.session.release();
            return;
        }
        if state.recording {
            state.recording = false;
            drop(state);
            let _ = app.emit_to("settings", "same-shortcut", ());
            return;
        }
        // RegisterHotKey has MOD_NOREPEAT on Windows. Each message is a
        // distinct press even when a polled release from the last one is late.
        #[cfg(windows)]
        state.session.release();
        let next = state.session.press();
        drop(state);
        effect(app, next);
    });
}

fn cancel(app: &AppHandle, id: Id, restore: bool) {
    let sheet = {
        let mut state = lock(app);
        if !state.session.cancel(id) {
            return;
        }
        state.sheet.take()
    };
    emit(app, id, "cancel");
    if restore {
        if let Some(s) = sheet {
            platform::restore(s.origin);
        }
    }
    let _ = window(app, "overlay").hide();
}

#[tauri::command]
pub fn cancel_session(app: AppHandle, window: WebviewWindow, id: Id) -> Cmd {
    from(&window, "overlay")?;
    main_thread(&app, move |app| cancel(app, id, true));
    Ok(())
}

#[tauri::command]
pub fn request_finish(app: AppHandle, window: WebviewWindow, id: Id) -> Cmd {
    from(&window, "overlay")?;
    let event = lock(&app).session.finish(id);
    effect(&app, event);
    Ok(())
}

#[tauri::command]
pub fn retry_export(app: AppHandle, window: WebviewWindow, id: Id) -> Cmd {
    from(&window, "overlay")?;
    lock(&app)
        .session
        .retry_export(id)
        .then_some(())
        .ok_or("expired")
}

fn image_size(bytes: &[u8], screen: Display) -> bool {
    if bytes.len() < 33
        || bytes.len() > 208 * 1024 * 1024
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || &bytes[12..16] != b"IHDR"
    {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    width > 0 && height > 0 && width <= screen.width && height <= screen.height
}

#[tauri::command]
pub fn complete(app: AppHandle, window: WebviewWindow, request: Request<'_>) -> Cmd {
    from(&window, "overlay")?;
    let id: Id = request
        .headers()
        .get("x-scribl-session")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.parse().ok())
        .ok_or("missing drawing")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("missing PNG");
    };
    let sheet = {
        let mut state = lock(&app);
        let sheet = state
            .sheet
            .as_ref()
            .filter(|s| s.id == id && s.desktop == DESKTOP.load(Ordering::SeqCst))
            .ok_or("stale drawing")?;
        if !image_size(bytes, sheet.screen) || !state.session.claim(id) {
            return Err("invalid drawing");
        }
        state.sheet.take().expect("active sheet")
    };
    let sequence = match platform::copy_png(bytes, &window) {
        Ok(sequence) => sequence,
        Err(error) => {
            let mut state = lock(&app);
            let retry = state.session.retry(id);
            state.sheet = Some(sheet);
            drop(state);
            if !retry {
                cancel(&app, id, true);
            }
            return Err(error);
        }
    };
    let copied = Instant::now();
    if let Some(start) = sheet.finishing {
        timing("finish to clipboard", start);
    }
    platform::restore(sheet.origin);
    let _ = window.hide();
    let binding = {
        let mut state = lock(&app);
        state.session.complete(id, sheet.desktop, copied);
        state.config.prefs.shortcut.clone()
    };
    if let Some(draft) = sheet.draft {
        // Shortcut modifiers can outlive the trigger key. Wait briefly for their
        // release and for focus to return. Never replay paste after a new sketch.
        thread::spawn(move || {
            let mut restored = false;
            loop {
                thread::sleep(Duration::from_millis(12));
                // A brief key-up or focus update can own the lock here.
                // Wait on the worker, then check the original deadline. The
                // final native callback stays nonblocking on the UI thread.
                if !paste_allowed(&lock(&app), id) {
                    timing("delivery expired", copied);
                    break;
                }
                let current = platform::foreground();
                if current != sheet.origin {
                    // Never wait through a switch to an unrelated application.
                    if !restored && platform::app_or_unfocused(current) {
                        continue;
                    }
                    timing("foreground changed", copied);
                    break;
                }
                // Give the original window one event cycle to restore its
                // child control. Any subsequent foreground change cancels.
                if !restored {
                    restored = true;
                    continue;
                }
                if !platform::released(&binding) {
                    continue;
                }
                // No retry after the identity check or any native paste attempt.
                let posted = platform::paste(&draft, sequence, &binding, id);
                timing(
                    if posted {
                        "paste posted"
                    } else {
                        "paste declined"
                    },
                    copied,
                );
                break;
            }
        });
    }
    Ok(())
}

pub fn window_event(app: &AppHandle, label: &str, event: &tauri::WindowEvent) {
    use tauri::WindowEvent;
    match (label, event) {
        ("settings", WindowEvent::Focused(false)) => close_settings(app),
        ("settings", WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            close_settings(app);
        }
        ("overlay", WindowEvent::CloseRequested { api, .. }) => {
            // This webview is reused. A close can arrive after hiding it or
            // while the clipboard writer owns the sheet.
            api.prevent_close();
            if let Some(id) = lock_current(app) {
                cancel(app, id, false);
            }
        }
        ("overlay", _) => {
            let id = {
                let mut state = lock(app);
                let Some(sheet) = state.sheet.as_mut() else {
                    return;
                };
                match event {
                    WindowEvent::Focused(true) => {
                        if !sheet.focused {
                            timing("activation", sheet.started);
                        }
                        sheet.focused = true;
                        return;
                    }
                    WindowEvent::Focused(false) if sheet.focused => sheet.id,
                    WindowEvent::ScaleFactorChanged { scale_factor, .. }
                        if sheet.focused && (scale_factor - sheet.screen.scale).abs() > 0.01 =>
                    {
                        sheet.id
                    }
                    WindowEvent::Resized(size)
                        if sheet.focused
                            && (size.width.abs_diff(sheet.screen.width) > 1
                                || size.height.abs_diff(sheet.screen.height) > 1) =>
                    {
                        sheet.id
                    }
                    _ => return,
                }
            };
            cancel(app, id, false);
        }
        _ => {}
    }
}
