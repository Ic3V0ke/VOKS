use crate::{
    desktop_runtime,
    phone::PhoneController,
    recording::{self, Recorder},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Answer,
    Reject,
    Hangup,
    Mute,
    Show,
    Hide,
    Record,
}

#[derive(Clone, Serialize)]
pub struct Binding {
    key: String,
    error: Option<&'static str>,
}

pub struct Hotkeys {
    path: PathBuf,
    entries: Mutex<BTreeMap<Action, Binding>>,
}

impl Hotkeys {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn restore(&self, app: &AppHandle) {
        let Some(saved) = fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<Action, String>>(&bytes).ok())
        else {
            return;
        };
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        for (action, key) in saved {
            let result = parse(&key).and_then(|shortcut| {
                if app.global_shortcut().is_registered(shortcut) {
                    return Err("HOTKEY_DUPLICATE");
                }
                register(app, action, shortcut)
            });
            entries.insert(
                action,
                Binding {
                    key,
                    error: result.err(),
                },
            );
        }
    }

    fn persist(&self, entries: &BTreeMap<Action, Binding>) -> Result<(), &'static str> {
        let keys: BTreeMap<_, _> = entries
            .iter()
            .map(|(action, entry)| (action, &entry.key))
            .collect();
        let temporary = self.path.with_extension("tmp");
        let data = serde_json::to_vec_pretty(&keys).map_err(|_| "HOTKEY_SAVE_FAILED")?;
        fs::create_dir_all(self.path.parent().ok_or("HOTKEY_SAVE_FAILED")?)
            .map_err(|_| "HOTKEY_SAVE_FAILED")?;
        fs::write(&temporary, data).map_err(|_| "HOTKEY_SAVE_FAILED")?;
        fs::rename(&temporary, &self.path).map_err(|_| "HOTKEY_SAVE_FAILED")
    }

    fn update(
        &self,
        app: &AppHandle,
        action: Action,
        key: Option<String>,
    ) -> Result<BTreeMap<Action, Binding>, String> {
        let mut entries = self.entries.lock().map_err(|_| "HOTKEY_SAVE_FAILED")?;
        let previous = entries
            .get(&action)
            .filter(|entry| entry.error.is_none())
            .and_then(|entry| parse(&entry.key).ok());
        let next = key.as_deref().map(parse).transpose()?;
        if next.is_some() && next == previous {
            return Ok(entries.clone());
        }
        if let Some(shortcut) = next {
            if entries
                .iter()
                .any(|(other, entry)| *other != action && parse(&entry.key) == Ok(shortcut))
            {
                return Err("HOTKEY_DUPLICATE".into());
            }
            register(app, action, shortcut)?;
        }
        if let Some(shortcut) = previous {
            if app.global_shortcut().unregister(shortcut).is_err() {
                if let Some(next) = next {
                    let _ = app.global_shortcut().unregister(next);
                }
                return Err("HOTKEY_RELEASE_FAILED".into());
            }
        }
        let mut updated = entries.clone();
        if let Some(shortcut) = next {
            updated.insert(
                action,
                Binding {
                    key: shortcut.into_string(),
                    error: None,
                },
            );
        } else {
            updated.remove(&action);
        }
        if let Err(error) = self.persist(&updated) {
            if let Some(next) = next {
                let _ = app.global_shortcut().unregister(next);
            }
            if let Some(previous) = previous {
                if let Err(reason) = register(app, action, previous) {
                    entries.get_mut(&action).expect("existing binding").error = Some(reason);
                }
            }
            return Err(error.into());
        }
        *entries = updated;
        Ok(entries.clone())
    }
}

fn parse(key: &str) -> Result<Shortcut, &'static str> {
    if key.len() > 64 || !key.is_ascii() {
        return Err("HOTKEY_INVALID");
    }
    let shortcut: Shortcut = key.parse().map_err(|_| "HOTKEY_INVALID")?;
    if !shortcut
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT)
        || shortcut.mods.contains(Modifiers::SUPER)
        || matches!(shortcut.key, Code::Delete | Code::Tab | Code::Escape)
    {
        return Err("HOTKEY_INVALID");
    }
    Ok(shortcut)
}

fn register(app: &AppHandle, action: Action, shortcut: Shortcut) -> Result<(), &'static str> {
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                // Dispatch only committed bindings, outside the UI thread used by RegisterHotKey.
                let active = app.state::<Hotkeys>().entries.lock().is_ok_and(|entries| {
                    entries.get(&action).is_some_and(|entry| {
                        entry.error.is_none() && parse(&entry.key) == Ok(shortcut)
                    })
                });
                if active {
                    if let Err(error) = dispatch(&app, action).await {
                        let _ = app.emit("voks-hotkey-error", error);
                    }
                }
            });
        })
        .map_err(|_| "HOTKEY_UNAVAILABLE")
}

async fn dispatch(app: &AppHandle, action: Action) -> Result<(), String> {
    match action {
        Action::Show => desktop_runtime::show(app),
        Action::Hide => {
            if let Some(window) = app
                .get_webview_window("main")
                .filter(|window| window.is_visible().unwrap_or(false))
            {
                window.minimize().map_err(|error| error.to_string())?;
            }
        }
        Action::Record => {
            let recorder = app.state::<Arc<Recorder>>();
            if let Some(call_id) = recorder.recording_call() {
                recording::voks_record_stop(recorder, call_id);
            } else if let Some(call_id) = app.state::<PhoneController>().recordable_call() {
                recording::voks_record_start(app.clone(), call_id).await?;
            }
        }
        Action::Answer | Action::Reject | Action::Hangup | Action::Mute => {
            if matches!(action, Action::Answer | Action::Reject)
                && crate::incoming::hotkey_response(app, action == Action::Answer).await?
            {
                return Ok(());
            }
            let phone = app.state::<PhoneController>().inner().clone();
            crate::blocking(move || phone.call_hotkey(action)).await?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn voks_hotkeys(app: AppHandle) -> Result<BTreeMap<Action, Binding>, String> {
    crate::blocking(move || {
        let state: State<'_, Hotkeys> = app.state();
        state
            .entries
            .lock()
            .map(|entries| entries.clone())
            .map_err(|_| "HOTKEY_SAVE_FAILED".into())
    })
    .await
}

#[tauri::command]
pub async fn voks_hotkey_set(
    app: AppHandle,
    action: Action,
    key: Option<String>,
) -> Result<BTreeMap<Action, Binding>, String> {
    crate::blocking(move || app.state::<Hotkeys>().update(&app, action, key)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_normalize_modifiers_and_reject_unsafe_keys() {
        assert_eq!(parse("Ctrl+Alt+F9"), parse("Alt+Control+F9"));
        let key = parse("Ctrl+Shift+K").unwrap();
        assert_eq!(parse(&key.into_string()), Ok(key));
        for key in [
            "K",
            "Shift+F9",
            "Ctrl+Alt+Delete",
            "Alt+Tab",
            "Super+Ctrl+X",
            "Ctrl++X",
        ] {
            assert_eq!(parse(key), Err("HOTKEY_INVALID"), "{key}");
        }
    }
}
