use crate::bridge::BridgeManager;
use crate::recording::Recorder;
use std::sync::{Arc, atomic::{AtomicBool, AtomicU8, Ordering::Relaxed}};
use serde::Serialize;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    App, AppHandle, Emitter, Manager, WebviewWindowBuilder,
};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
    RegKey,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "VOKS Desktop";
const REC: u8 = 4;
static OPENING_MAIN: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct TrayStatus {
    desired: AtomicU8,
    displayed: AtomicU8,
}

pub fn tray_phone(app: &AppHandle, status: u8) {
    update_tray(app, REC, status);
}

pub fn tray_recording(app: &AppHandle, recording: bool) {
    update_tray(app, !REC, if recording { REC } else { 0 });
}

fn update_tray(app: &AppHandle, preserve: u8, value: u8) {
    let Some(status) = app.try_state::<TrayStatus>() else { return };
    #[allow(deprecated)] // Keep compatibility with Rust versions before try_update.
    let updated = status.desired.fetch_update(Relaxed, Relaxed, |old| {
        let next = (old & preserve) | value;
        (old != next).then_some(next)
    });
    if updated.is_err() { return; }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let status = handle.state::<TrayStatus>();
        let next = status.desired.load(Relaxed);
        let previous = status.displayed.swap(next, Relaxed);
        let Some(tray) = handle.tray_by_id("voks") else { return };
        let label = match next & !REC {
            1 => "Телефон подключён",
            2 => "Входящий вызов",
            3 => "Активный вызов",
            _ => "Нет связи",
        };
        let rec = next & REC != 0;
        let _ = tray.set_tooltip(Some(format!("VOKS Desktop · {label}{}", if rec { " · REC" } else { "" })));
        if (previous & REC != 0) != rec {
            if let Some(icon) = handle.default_window_icon() {
                let icon = if rec { record_badge(icon) } else { icon.clone() };
                let _ = tray.set_icon(Some(icon));
            }
        }
    });
}

fn record_badge(icon: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let (width, height) = (icon.width(), icon.height());
    let radius = (width.min(height) / 5).max(1) as i32;
    let center = (width as i32 - radius - 1, height as i32 - radius - 1);
    let mut rgba = icon.rgba().to_vec();
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let x = index as i32 % width as i32 - center.0;
        let y = index as i32 / width as i32 - center.1;
        let distance = x * x + y * y;
        if distance <= radius * radius {
            let fill = (radius - 1) * (radius - 1);
            pixel.copy_from_slice(if distance <= fill { &[255, 69, 58, 255] } else { &[255, 255, 255, 255] });
        }
    }
    tauri::image::Image::new_owned(rgba, width, height)
}

#[derive(Serialize)]
pub struct Startup {
    enabled: bool,
    minimized: bool,
}

pub fn startup() -> Startup {
    let value = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(RUN_NAME))
        .ok();
    Startup {
        enabled: value.is_some(),
        minimized: value
            .as_ref()
            .is_none_or(|value| value.ends_with(" --minimized")),
    }
}

pub fn set_startup(enabled: bool, minimized: bool) -> Result<(), String> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let exe = std::env::current_exe().map_err(|_| "STARTUP_PATH_FAILED")?;
        let suffix = if minimized { " --minimized" } else { "" };
        let value = format!("\"{}\"{suffix}", exe.display());
        let (key, _) = user
            .create_subkey(RUN_KEY)
            .map_err(|_| "STARTUP_WRITE_FAILED")?;
        key.set_value(RUN_NAME, &value)
            .map_err(|_| "STARTUP_WRITE_FAILED".into())
    } else {
        let result = user
            .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
            .and_then(|key| key.delete_value(RUN_NAME));
        match result {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("STARTUP_WRITE_FAILED".into()),
        }
    }
}

pub fn show(app: &AppHandle) {
    if OPENING_MAIN.swap(true, Relaxed) { return; }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = (|| {
            let window = match app.get_webview_window("main") {
                Some(window) => window,
                None => {
                    let config = app.config().app.windows.iter().find(|config| config.label == "main")
                        .ok_or(tauri::Error::WindowNotFound)?;
                    WebviewWindowBuilder::from_config(&app, config)?.build()?
                }
            };
            window.show()?;
            window.unminimize()?;
            window.set_focus()?;
            Ok::<_, tauri::Error>(())
        })();
        OPENING_MAIN.store(false, Relaxed);
        if result.is_err() {
            let _ = app.emit("voks-hotkey-error", "WINDOW_OPEN_FAILED");
        }
    });
}

pub fn install_tray(app: &App) -> tauri::Result<()> {
    app.manage(TrayStatus::default());
    let open = MenuItem::with_id(app, "open", "Открыть VOKS", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = TrayIconBuilder::with_id("voks")
        .tooltip("VOKS Desktop · Нет связи")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app),
            "quit" => {
                app.state::<Arc<Recorder>>().shutdown();
                app.state::<BridgeManager>().stop();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                tauri::tray::TrayIconEvent::Click {
                    button: tauri::tray::MouseButton::Left,
                    button_state: tauri::tray::MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
