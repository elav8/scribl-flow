use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

const COLORS: [&str; 8] = [
    "#ed432d", "#fc8928", "#ffd627", "#19b267", "#207aff", "#9954ea", "#101114", "#ffffff",
];
const INVALID: &str = "Use a modifier with a letter, number or Space.";
const TAKEN: &str = "Shortcut unavailable. Choose another.";
const SAVE: &str = "Could not save settings.";
const STARTUP: &str = "Could not update login settings.";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub color: String,
    pub size: u8,
    pub shortcut: String,
    pub paste: bool,
    #[serde(default)]
    pub login: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            color: COLORS[0].to_owned(),
            size: 4,
            shortcut: if cfg!(target_os = "macos") {
                "Control+Shift+KeyD"
            } else {
                "Control+Shift+Space"
            }
            .to_owned(),
            paste: true,
            login: false,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    color: Option<String>,
    size: Option<u8>,
    shortcut: Option<String>,
    paste: Option<bool>,
    login: Option<bool>,
}

impl Patch {
    pub fn marker_only(&self) -> bool {
        self.shortcut.is_none() && self.paste.is_none() && self.login.is_none()
    }
}

impl Preferences {
    pub fn validate(&self) -> Result<Shortcut, &'static str> {
        if !COLORS.contains(&self.color.as_str()) || !(1..=16).contains(&self.size) {
            return Err("Choose a preset color and a size from 1 to 16.");
        }
        let Some((mods, key)) = self.shortcut.rsplit_once('+') else {
            return Err(INVALID);
        };
        if !mods
            .split('+')
            .all(|m| matches!(m, "Control" | "Alt" | "Shift" | "Super"))
        {
            return Err(INVALID);
        }
        let letter = key
            .strip_prefix("Key")
            .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_uppercase());
        let digit = key
            .strip_prefix("Digit")
            .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit());
        if !letter && !digit && key != "Space" {
            return Err(INVALID);
        }
        let binding = self.shortcut.parse().map_err(|_| INVALID)?;
        // The user needs the system paste shortcut for clipboard-only targets.
        // Intercepting it globally could also turn our own paste into a new sketch.
        let modifier = if cfg!(target_os = "macos") {
            Modifiers::SUPER
        } else {
            Modifiers::CONTROL
        };
        if binding == Shortcut::new(Some(modifier), Code::KeyV) {
            return Err("Keep the system paste shortcut available.");
        }
        Ok(binding)
    }

    fn patch(&self, p: Patch) -> Self {
        Self {
            color: p.color.unwrap_or_else(|| self.color.clone()),
            size: p.size.unwrap_or(self.size),
            shortcut: p.shortcut.unwrap_or_else(|| self.shortcut.clone()),
            paste: p.paste.unwrap_or(self.paste),
            login: p.login.unwrap_or(self.login),
        }
    }

    fn read(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|prefs| prefs.validate().is_ok())
            .unwrap_or_default()
    }

    fn write(&self, path: &Path) -> Result<(), &'static str> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| SAVE)?;
        let temp = path.with_extension("tmp");
        fs::create_dir_all(path.parent().ok_or(SAVE)?).map_err(|_| SAVE)?;
        fs::write(&temp, bytes).map_err(|_| SAVE)?;
        fs::rename(temp, path).map_err(|_| SAVE)
    }
}

#[derive(Default)]
pub struct Config {
    pub prefs: Preferences,
    pub bound: Option<Shortcut>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub prefs: Preferences,
    mac: bool,
    warning: Option<&'static str>,
    paste_access: bool,
}

#[cfg(target_os = "macos")]
fn login(app: &AppHandle, enabled: bool) -> Result<(), &'static str> {
    let handle = app.autolaunch();
    if enabled {
        handle.enable()
    } else {
        handle.disable()
    }
    .map_err(|_| STARTUP)
}

#[cfg(windows)]
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const APP: &str = "scribl-flow";

fn login_enabled(app: &AppHandle) -> bool {
    // Restrict Windows startup to this account even on an elevated desktop.
    // The plug-in's read check also respects Task Manager's startup override.
    #[cfg(windows)]
    if windows_registry::CURRENT_USER
        .open(RUN)
        .and_then(|key| key.get_string(APP))
        .is_err()
    {
        return false;
    }
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[cfg(windows)]
fn login(app: &AppHandle, enabled: bool) -> Result<(), &'static str> {
    // The plug-in's default writer can register for all users. Only touch
    // this installation's value in the current user's Run key.
    let key = windows_registry::CURRENT_USER
        .create(RUN)
        .map_err(|_| STARTUP)?;
    if !enabled {
        use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
        return match key.remove_value(APP) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
            Err(_) => Err(STARTUP),
        };
    }
    let exe = std::env::current_exe().map_err(|_| STARTUP)?;
    let command = format!("\"{}\"", exe.to_str().ok_or(STARTUP)?);
    let previous = key.get_string(APP).ok();
    key.set_string(APP, command).map_err(|_| STARTUP)?;
    match app.autolaunch().is_enabled() {
        Ok(true) => Ok(()),
        // Keep the requested registration visible in Startup apps. Never
        // override a separate decision made there or in Task Manager.
        Ok(false) => Err("Enable scribl-flow in Windows Startup apps."),
        Err(_) => {
            if let Some(previous) = previous {
                let _ = key.set_string(APP, previous);
            } else {
                let _ = key.remove_value(APP);
            }
            Err(STARTUP)
        }
    }
}

impl Config {
    pub fn load(app: &AppHandle) -> Self {
        let path = app.path().app_config_dir().map(|p| p.join("marker.json"));
        let mut prefs = path.map(|p| Preferences::read(&p)).unwrap_or_default();
        // The OS owns this setting, even if changed outside the app.
        prefs.login = login_enabled(app);
        let bound = prefs
            .validate()
            .ok()
            .filter(|_| !crate::platform::reserved(&prefs.shortcut))
            .filter(|k| app.global_shortcut().register(*k).is_ok());
        Self { prefs, bound }
    }

    pub fn current_settings(&mut self, app: &AppHandle) -> Settings {
        self.prefs.login = login_enabled(app);
        self.snapshot()
    }

    fn snapshot(&self) -> Settings {
        Settings {
            prefs: self.prefs.clone(),
            mac: cfg!(target_os = "macos"),
            warning: self.bound.is_none().then_some(TAKEN),
            paste_access: crate::platform::paste_access(),
        }
    }

    pub fn change(&mut self, app: &AppHandle, patch: Patch) -> Result<Settings, &'static str> {
        let rebind = patch.shortcut.is_some();
        // Login items may change outside of this process while the panel is open.
        self.prefs.login = login_enabled(app);
        let prefs = self.prefs.patch(patch);
        let key = prefs.validate()?;
        let path = app
            .path()
            .app_config_dir()
            .map_err(|_| SAVE)?
            .join("marker.json");
        let replace = rebind && self.bound != Some(key);
        if replace && crate::platform::reserved(&prefs.shortcut) {
            return Err(TAKEN);
        }
        let startup = prefs.login != self.prefs.login;
        let shortcuts = app.global_shortcut();
        if replace {
            // Keep the previous binding until the new key has been accepted by the OS.
            shortcuts.register(key).map_err(|_| TAKEN)?;
        }
        let save = (|| {
            if startup {
                login(app, prefs.login)?;
            }
            if let Err(error) = prefs.write(&path) {
                if startup {
                    let _ = login(app, self.prefs.login);
                }
                return Err(error);
            }
            Ok(())
        })();
        if let Err(error) = save {
            if replace {
                let _ = shortcuts.unregister(key);
            }
            return Err(error);
        }
        if replace {
            if let Some(previous) = self.bound.replace(key) {
                let _ = shortcuts.unregister(previous);
            }
        }
        self.prefs = prefs;
        Ok(self.snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_validate_before_durable_replacement() {
        let dir = std::env::temp_dir().join(format!("scribl-prefs-{}", std::process::id()));
        let path = dir.join("settings.json");
        let prefs = Preferences::default();
        assert_eq!(prefs.size, 4);
        assert!(prefs.paste && !prefs.login);
        assert!(prefs.validate().is_ok());
        prefs.write(&path).unwrap();
        let new = prefs.patch(Patch {
            color: Some(COLORS[3].to_string()),
            size: Some(16),
            shortcut: Some("Control+Shift+Space".into()),
            paste: Some(false),
            ..Patch::default()
        });
        assert!(new.validate().is_ok());
        new.write(&path).unwrap();
        assert_eq!(Preferences::read(&path), new);
        fs::write(&path, b"{").unwrap();
        assert_eq!(Preferences::read(&path), prefs);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn system_paste_cannot_become_the_global_drawing_shortcut() {
        let modifier = if cfg!(target_os = "macos") {
            "Super"
        } else {
            "Control"
        };
        let mut prefs = Preferences {
            shortcut: format!("{modifier}+KeyV"),
            ..Preferences::default()
        };
        assert!(prefs.validate().is_err());
        prefs.shortcut = format!("{modifier}+Shift+KeyV");
        assert!(prefs.validate().is_ok());
    }

    #[test]
    fn rejects_unbound_keys_and_untrusted_marker_values() {
        let prefs = Preferences::default();
        for key in [
            "KeyD",
            "Shift",
            "Control+Escape",
            "Alt+Alt+KeyD+KeyA",
            "Control+Keyx",
            "Fn+KeyZ",
        ] {
            assert!(prefs
                .patch(Patch {
                    shortcut: Some(key.into()),
                    ..Patch::default()
                })
                .validate()
                .is_err());
        }
        for size in [0, 17, 255] {
            assert!(prefs
                .patch(Patch {
                    size: Some(size),
                    ..Patch::default()
                })
                .validate()
                .is_err());
        }
        assert!(prefs
            .patch(Patch {
                color: Some("url(x)".into()),
                ..Patch::default()
            })
            .validate()
            .is_err());
    }
}
