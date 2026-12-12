#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod crop;
mod platform;
mod preferences;
mod runtime;
mod session;

use runtime::*;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = Menu::new(app)?;
    let item = |id: &str, title: &str| MenuItem::with_id(app, id, title, true, None::<&str>);
    menu.append(&item("draw", "Draw on screen")?)?;
    menu.append(&item("settings", "Settings…")?)?;
    #[cfg(target_os = "macos")]
    {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&item("capture", "Allow screen capture…")?)?;
        menu.append(&item("paste", "Allow auto-paste…")?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&item("quit", "Quit scribl-flow")?)?;

    #[cfg(target_os = "macos")]
    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    #[cfg(windows)]
    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    let builder = TrayIconBuilder::with_id("marker");
    #[cfg(target_os = "macos")]
    let builder = builder
        .icon_templated(icon)
        .autosave_name("com.elav8.scribl-flow.tray");
    #[cfg(windows)]
    let builder = builder.icon(icon);
    builder
        .tooltip("scribl-flow")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_settings(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "draw" => start_drawing(app),
            "settings" => show_settings(app),
            #[cfg(target_os = "macos")]
            "capture" => platform::request_capture(),
            #[cfg(target_os = "macos")]
            "paste" => platform::request_paste(),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                if args.iter().skip(1).any(|s| s == "--draw") {
                    start_drawing(&handle);
                } else {
                    show_settings(&handle);
                }
            });
        }))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, key, event| shortcut(app, key, event.state))
                .build(),
        )
        .manage(Shared::default())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            tray(app.handle())?;
            initialize(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| window_event(window.app_handle(), window.label(), event))
        .invoke_handler(tauri::generate_handler![
            get_settings,
            configure,
            recording,
            hide_settings,
            overlay_ready,
            draw_now,
            #[cfg(target_os = "macos")]
            request_paste_access,
            present,
            snapshot,
            cancel_session,
            request_finish,
            retry_export,
            complete,
            request_capture_access
        ])
        .run(tauri::generate_context!())
        .expect("Unable to run scribl-flow");
}
