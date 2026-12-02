#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod bridge;
mod bridge_adb;
mod bridge_audio;
mod bridge_wire;
mod desktop_runtime;
mod device;
mod hotkeys;
mod incoming;
mod lan;
mod lan_identity;
mod lan_transport;
mod local_media;
mod mic_processing;
pub mod pcm;
mod phone;
mod profile;
mod record_codec;
mod recording;
mod sounds;

use audio::{AudioCapture, AudioPlayback, Endpoints, MeterReading, WindowsAudio};
use bridge::{BridgeManager, BridgeOptions, Snapshot};
use device::{AdbProbe, DeviceConnection};
use lan::{LanManager, NetworkView};
use phone::{PhoneCommand, PhoneController, PhoneSettings, PhoneSnapshot};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{Manager, State, WebviewWindowBuilder, WindowEvent};

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn probe_android(app: tauri::AppHandle, transport_id: Option<u32>) -> Result<Value, String> {
    let script = app
        .path()
        .resolve(
            "scripts/probe-device.ps1",
            tauri::path::BaseDirectory::Resource,
        )
        .map_err(|error| error.to_string())?;
    #[cfg(debug_assertions)]
    let script = if script.is_file() {
        script
    } else {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/probe-device.ps1")
    };
    if !script.is_file() {
        return Err(
            "Could not find scripts/probe-device.ps1 next to VOKS.exe. Extract the complete ZIP."
                .into(),
        );
    }
    let output_directory = app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?
        .join("diagnostics");
    blocking(move || {
        AdbProbe {
            script,
            output_directory,
        }
        .probe(transport_id)
    })
    .await
}

#[tauri::command]
async fn audio_endpoints() -> Result<Endpoints, String> {
    blocking(audio::endpoints).await
}

#[tauri::command]
async fn bridge_phone_status(
    bridge: State<'_, BridgeManager>,
    transport_id: Option<u32>,
) -> Result<Value, String> {
    if bridge.active() {
        return Err("The phone is already serving the active audio bridge.".into());
    }
    blocking(move || bridge::phone_status(transport_id)).await
}

#[tauri::command]
fn start_audio_bridge(
    app: tauri::AppHandle,
    bridge: State<'_, BridgeManager>,
    audio: State<'_, WindowsAudio>,
    options: BridgeOptions,
) -> Result<(), String> {
    let report = app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?
        .join("diagnostics");
    audio.stop_meter();
    bridge.start(options, &report)
}

#[tauri::command]
fn stop_audio_bridge(bridge: State<'_, BridgeManager>) {
    bridge.stop();
}

#[tauri::command]
fn audio_bridge_stats(bridge: State<'_, BridgeManager>) -> Snapshot {
    bridge.snapshot()
}

#[tauri::command]
fn audio_bridge_control(
    bridge: State<'_, BridgeManager>,
    muted: bool,
    rx_gain: f32,
    tx_gain: f32,
) -> Result<(), String> {
    bridge.control(muted, rx_gain, tx_gain)
}

#[tauri::command]
fn audio_bridge_tone(bridge: State<'_, BridgeManager>) -> Result<(), String> {
    bridge.tone()
}

#[tauri::command]
async fn start_meter(
    audio: State<'_, WindowsAudio>,
    bridge: State<'_, BridgeManager>,
    window: tauri::Window,
    device_id: String,
) -> Result<(), String> {
    if bridge.active() {
        return Err("Stop the audio bridge before testing a microphone.".into());
    }
    let audio = audio.inner().clone();
    blocking(move || {
        audio.start_meter(&device_id)?;
        if !window.is_focused().unwrap_or(false) {
            audio.stop_meter();
            return Err("Keep the VOKS window focused while starting the microphone test.".into());
        }
        Ok(())
    })
    .await
}

#[tauri::command]
fn read_meter(audio: State<'_, WindowsAudio>) -> Result<MeterReading, String> {
    audio.read_meter()
}

#[tauri::command]
fn stop_meter(audio: State<'_, WindowsAudio>) {
    audio.stop_meter();
}

#[tauri::command]
async fn play_tone(
    audio: State<'_, WindowsAudio>,
    bridge: State<'_, BridgeManager>,
    device_id: String,
) -> Result<(), String> {
    if bridge.active() {
        return Err("Stop the audio bridge before playing a local test tone.".into());
    }
    let audio = audio.inner().clone();
    blocking(move || audio.play_probe_tone(&device_id)).await
}

#[tauri::command]
fn phone_snapshot(phone: State<'_, PhoneController>) -> PhoneSnapshot {
    phone.snapshot()
}

#[tauri::command]
fn phone_settings(phone: State<'_, PhoneController>) -> PhoneSettings {
    phone.settings()
}

#[tauri::command]
async fn save_phone_settings(
    phone: State<'_, PhoneController>,
    sounds: State<'_, Arc<sounds::SoundEngine>>,
    settings: PhoneSettings,
) -> Result<(), String> {
    let phone = phone.inner().clone();
    let sounds = Arc::clone(sounds.inner());
    blocking(move || {
        let (device, volume) = settings.sound_output();
        phone.save_settings(settings)?;
        sounds.output(device, volume);
        Ok(())
    }).await
}

#[tauri::command]
async fn save_adb_settings(
    phone: State<'_, PhoneController>,
    transport_id: Option<u32>,
    fallback: bool,
) -> Result<(), String> {
    let phone = phone.inner().clone();
    blocking(move || phone.save_adb_settings(transport_id, fallback)).await
}

#[tauri::command]
async fn phone_command(
    phone: State<'_, PhoneController>,
    command: PhoneCommand,
) -> Result<Value, String> {
    let phone = phone.inner().clone();
    blocking(move || phone.submit(command)).await
}

#[tauri::command]
async fn phone_clipboard_number() -> Result<String, String> {
    blocking(phone::clipboard_number).await
}

#[tauri::command]
fn network_view(lan: State<'_, Arc<LanManager>>) -> NetworkView {
    lan.view()
}

#[tauri::command]
fn network_pair(lan: State<'_, Arc<LanManager>>, address: String) -> Result<(), String> {
    lan.inner().pair(address)
}

#[tauri::command]
fn network_confirm(lan: State<'_, Arc<LanManager>>, allow: bool) {
    lan.confirm(allow);
}

#[tauri::command]
async fn network_forget(lan: State<'_, Arc<LanManager>>) -> Result<(), String> {
    let lan = Arc::clone(lan.inner());
    blocking(move || lan.forget()).await
}

#[tauri::command]
async fn network_set_address(
    lan: State<'_, Arc<LanManager>>,
    address: String,
) -> Result<(), String> {
    let lan = Arc::clone(lan.inner());
    blocking(move || lan.set_address(address)).await
}

#[tauri::command]
async fn network_restore_shizuku(app: tauri::AppHandle) -> Result<(), String> {
    let peer = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "LAN_STORE_UNAVAILABLE")?
        .join("wireless-peer.json");
    blocking(move || {
        let remembered: bridge_adb::RememberedPhone = std::fs::read(peer)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or("NO_AUTHORIZED_ADB_RECOVERY")?;
        let forward = bridge_adb::Forward::open_remembered(None, Some(&remembered))?;
        let mut wire = forward.connect().map_err(|_| "CONTROL_CONNECTION_FAILED")?;
        bridge_wire::authenticate(&mut wire, forward.token(), 0, 0, 0)
            .map_err(|_| "CONTROL_AUTH_FAILED")?;
        let mut bytes = [0; bridge_wire::MAX_PAYLOAD];
        let packet = bridge_wire::read_packet(&mut wire, &mut bytes)
            .map_err(|_| "CONTROL_CONNECTION_FAILED")?;
        if packet.kind != bridge_wire::STATUS {
            return Err("CONTROL_AUTH_FAILED".into());
        }
        forward.restore_shizuku();
        Ok(())
    })
    .await
}

#[tauri::command]
fn desktop_startup() -> desktop_runtime::Startup {
    desktop_runtime::startup()
}

#[tauri::command]
async fn desktop_set_startup(enabled: bool, minimized: bool) -> Result<(), String> {
    blocking(move || desktop_runtime::set_startup(enabled, minimized)).await
}

#[tauri::command]
fn desktop_open_release(tag: String) -> Result<(), String> {
    if tag.len() > 64 || !tag.starts_with("v")
        || !tag.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return Err("INVALID_RELEASE_TAG".into());
    }
    std::process::Command::new("explorer.exe")
        .arg(format!("https://github.com/Ic3V0ke/VOKS/releases/tag/{tag}"))
        .spawn().map(drop).map_err(|_| "RELEASE_OPEN_FAILED".into())
}

fn main() {
    let show_at_start = Arc::new(AtomicBool::new(
        !std::env::args_os().any(|arg| arg == "--minimized"),
    ));
    let show_requested = Arc::clone(&show_at_start);
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(move |app, args, _| {
            if !args.iter().any(|arg| arg == "--minimized") {
                show_requested.store(true, Ordering::Relaxed);
                if app.try_state::<PhoneController>().is_some() {
                    desktop_runtime::show(app);
                }
            }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(WindowsAudio::default())
        .manage(BridgeManager::default())
        .manage(incoming::Runtime::default())
        .register_asynchronous_uri_scheme_protocol("voks-media", |context, request, responder| {
            let library = Arc::clone(context.app_handle().state::<Arc<profile::Library>>().inner());
            tauri::async_runtime::spawn_blocking(move || responder.respond(local_media::serve(&library, request)));
        })
        .setup(move |app| {
            let directory = app.path().app_local_data_dir()?;
            let sounds = Arc::new(sounds::SoundEngine::open(directory.clone()));
            app.manage(Arc::clone(&sounds));
            let library = Arc::new(profile::Library::open(directory.clone()));
            let recorder = Arc::new(recording::Recorder::new(app.handle().clone(), library.clone()));
            recorder.recover();
            let lan = Arc::new(LanManager::new(&directory));
            let (phone, start_phone) =
                PhoneController::prepare(app.handle().clone(), Arc::clone(&lan))?;
            let (device, volume) = phone.settings().sound_output();
            sounds.output(device, volume);
            app.manage(library);
            app.manage(recorder);
            app.manage(phone);
            app.manage(lan);
            app.manage(hotkeys::Hotkeys::new(directory.join("hotkeys.json")));
            let handle = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || handle.state::<hotkeys::Hotkeys>().restore(&handle));

            // Keep the incoming alert warm. Tray-only startup needs no main renderer.
            for config in app.config().app.windows.iter().filter(|config| config.label == "incoming") {
                WebviewWindowBuilder::from_config(app.handle(), config)?.build()?;
            }
            incoming::prepare(app.handle());
            desktop_runtime::install_tray(app)?;
            start_phone()?;
            if show_at_start.load(Ordering::Relaxed) {
                desktop_runtime::show(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "incoming" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    incoming::dismiss(window.app_handle());
                }
                return;
            }
            if window.label() != "main" {
                return;
            }
            if matches!(event, WindowEvent::Focused(false) | WindowEvent::Destroyed) {
                window.state::<WindowsAudio>().stop_meter();
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let recorder = window.state::<Arc<recording::Recorder>>();
                if window.state::<Arc<profile::Library>>().preferences().close_to_tray {
                    let _ = window.hide();
                } else {
                    recorder.shutdown();
                    window.state::<BridgeManager>().stop();
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            probe_android,
            audio_endpoints,
            start_meter,
            read_meter,
            stop_meter,
            play_tone,
            bridge_phone_status,
            start_audio_bridge,
            stop_audio_bridge,
            audio_bridge_stats,
            audio_bridge_control,
            audio_bridge_tone,
            phone_snapshot,
            phone_settings,
            save_phone_settings,
            save_adb_settings,
            phone_command,
            phone_clipboard_number,
            network_view,
            network_pair,
            network_confirm,
            network_forget,
            network_set_address,
            network_restore_shizuku,
            desktop_startup,
            desktop_set_startup,
            desktop_open_release,
            hotkeys::voks_hotkeys,
            hotkeys::voks_hotkey_set,
            sounds::voks_sounds,
            sounds::voks_sound_licenses,
            sounds::voks_sound_update,
            sounds::voks_sound_event,
            sounds::voks_sound_preview,
            sounds::voks_sound_import,
            incoming::voks_incoming_scene,
            incoming::voks_incoming_monitors,
            incoming::voks_incoming_preview,
            incoming::voks_incoming_action,
            incoming::voks_incoming_drag,
            incoming::voks_incoming_open_call,
            incoming::voks_incoming_shape,
            incoming::voks_incoming_finished,
            profile::voks_profile,
            profile::voks_save_prefs,
            profile::voks_pin_toggle,
            profile::voks_pin_remove,
            profile::voks_pin_move,
            profile::voks_avatar_save,
            profile::voks_avatar_remove,
            recording::voks_recording,
            recording::voks_record_start,
            recording::voks_record_stop,
            recording::voks_record_pick_folder,
            recording::voks_record_open,
            recording::voks_record_remove
        ])
        .run(tauri::generate_context!())
        .expect("VOKS desktop initialization failed");
}
