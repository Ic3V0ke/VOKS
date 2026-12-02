use crate::audio::{self, AudioCapture, WindowsAudio};
use crate::bridge::{BridgeManager, BridgeOptions};
use crate::bridge_adb::{Forward, RememberedPhone};
use crate::bridge_wire as wire;
use crate::incoming::{self, CallPresence, Caller};
use crate::lan::LanManager;
use crate::lan_identity::{PhonePeer, Pin};
use crate::lan_transport::{LanAudioTarget, LanSocket, WireSocket};
use crate::profile::{self, HistoryEntry, Library};
use crate::recording::{BridgeEnd, Recorder};
use crate::sounds::{Event as SoundEvent, SoundEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

const POLL: Duration = Duration::from_millis(330);
const IDLE_POLL: Duration = Duration::from_millis(1050);

pub fn clipboard_number() -> Result<String, String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    struct Clipboard;
    impl Drop for Clipboard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    // Read a bounded number of UTF-16 code units while the clipboard block is locked.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("CLIPBOARD_BUSY".into());
        }
        let _clipboard = Clipboard;
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            return Err("INVALID_CLIPBOARD_NUMBER".into());
        }
        let count = (GlobalSize(handle) / 2).min(65);
        let pointer = GlobalLock(handle).cast::<u16>();
        if pointer.is_null() {
            return Err("CLIPBOARD_BUSY".into());
        }
        let memory = std::slice::from_raw_parts(pointer, count);
        let length = memory.iter().position(|&item| item == 0);
        let value = length.and_then(|length| String::from_utf16(&memory[..length]).ok());
        GlobalUnlock(handle);
        value
            .map(|value| value.trim().to_owned())
            .filter(|value| {
                value.chars().any(|c| c.is_ascii_digit())
                    && value
                        .chars()
                        .all(|c| "0123456789+ ()-.\u{a0}\u{202f}".contains(c))
            })
            .ok_or_else(|| "INVALID_CLIPBOARD_NUMBER".into())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum CallState {
    Idle,
    Connecting,
    Dialing,
    Ringing,
    Active,
    Holding,
    Disconnecting,
    Disconnected,
    Error,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Target {
    Phone,
    Pc,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Call {
    call_id: String,
    direction: String,
    phone_number: Option<String>,
    contact_name: Option<String>,
    phone_account_id: Option<String>,
    state: CallState,
    created_at: u64,
    connected_at: Option<u64>,
    ended_at: Option<u64>,
    disconnect_cause: Option<String>,
    hidden_number: bool,
    can_hold: bool,
    can_control: bool,
    select_account: bool,
    audio_target: Target,
    audio_bridge_state: String,
    muted: bool,
    automatic_phone_audio: bool,
}

fn active_pc_call(calls: &[Call]) -> Option<&Call> {
    calls
        .iter()
        .find(|call| call.state == CallState::Active && call.audio_target == Target::Pc)
}

fn release_reason(calls: &[Call], call_id: &str) -> BridgeEnd {
    match calls.iter().find(|call| call.call_id == call_id) {
        None => BridgeEnd::CallEnded,
        Some(call)
            if matches!(
                call.state,
                CallState::Disconnecting | CallState::Disconnected | CallState::Error
            ) =>
        {
            BridgeEnd::CallEnded
        }
        Some(_) => BridgeEnd::RouteChanged,
    }
}

fn ringing_call(calls: &[Call]) -> Option<&Call> {
    calls
        .iter()
        .find(|call| call.state == CallState::Ringing && call.can_control)
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Sim {
    id: String,
    label: String,
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Agent {
    protocol_version: u8,
    dialer_role: bool,
    phone_permission: bool,
    contacts_permission: bool,
    shizuku_ready: bool,
    sim_accounts: Vec<Sim>,
    calls: Vec<Call>,
    model: Option<String>,
    android_release: Option<String>,
}

#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSnapshot {
    agent: Option<Agent>,
    error: Option<String>,
    audio: Option<AudioView>,
    connection_state: &'static str,
    transport: Option<&'static str>,
    control_rtt_ms: Option<u64>,
    last_connected_at: Option<u64>,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct AudioView {
    call_id: String,
    phase: &'static str,
    error: Option<String>,
    muted: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PhoneSettings {
    input_id: Option<String>,
    output_id: Option<String>,
    preferred_sim: Option<String>,
    transport_id: Option<u32>,
    rx_gain: f32,
    tx_gain: f32,
    mic_processing: crate::mic_processing::Settings,
    ring_volume: f32,
    auto_bridge: bool,
    auto_phone_calls: bool,
    mic_on_start: bool,
    adb_fallback: bool,
    resume_audio: bool,
}

impl Default for PhoneSettings {
    fn default() -> Self {
        Self {
            input_id: None,
            output_id: None,
            preferred_sim: None,
            transport_id: None,
            rx_gain: 1.0,
            tx_gain: 1.0,
            mic_processing: crate::mic_processing::Settings::default(),
            ring_volume: 0.6,
            auto_bridge: true,
            auto_phone_calls: false,
            mic_on_start: false,
            adb_fallback: false,
            resume_audio: true,
        }
    }
}

impl PhoneSettings {
    pub fn sound_output(&self) -> (Option<String>, f32) {
        (self.output_id.clone(), self.ring_volume)
    }

    fn valid(&self) -> bool {
        (0.0..=2.0).contains(&self.rx_gain)
            && (0.0..=2.0).contains(&self.tx_gain)
            && self.mic_processing.valid()
            && (0.0..=1.0).contains(&self.ring_volume)
            && self
                .transport_id
                .is_none_or(|id| (1..=i32::MAX as u32).contains(&id))
            && [&self.input_id, &self.output_id, &self.preferred_sim]
                .into_iter()
                .all(|id| {
                    id.as_ref()
                        .is_none_or(|id| !id.is_empty() && id.len() <= 512)
                })
    }

    fn read(path: &PathBuf) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(Self::valid)
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Operation {
    CallDial,
    CallAnswer,
    CallReject,
    CallHangup,
    CallHold,
    CallResume,
    CallSendDtmf,
    CallGetState,
    CallGetSimAccounts,
    CallGetContacts,
    CallSetAudioTarget,
    AudioSetMute,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneCommand {
    #[serde(rename = "type")]
    operation: Operation,
    #[serde(skip_serializing_if = "Option::is_none")]
    call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sim_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<Target>,
    #[serde(skip_serializing_if = "Option::is_none")]
    muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    digit: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<u32>,
}

impl PhoneCommand {
    pub fn incoming_response(call_id: String, accept: bool) -> Self {
        let mut command = Self::new(if accept { Operation::CallAnswer } else { Operation::CallReject });
        command.call_id = Some(call_id);
        command
    }

    fn new(operation: Operation) -> Self {
        Self {
            operation,
            call_id: None,
            number: None,
            sim_id: None,
            target: None,
            muted: None,
            digit: None,
            query: None,
            offset: None,
        }
    }

    fn supplied(&mut self, settings: &PhoneSettings, agent: &Agent) {
        if matches!(self.operation, Operation::CallDial | Operation::CallAnswer) {
            self.target = Some(if settings.auto_bridge && agent.shizuku_ready {
                Target::Pc
            } else {
                Target::Phone
            });
            self.muted = Some(!settings.mic_on_start);
        }
        if self.operation == Operation::CallDial && self.sim_id.is_none() {
            self.sim_id = agent
                .sim_accounts
                .iter()
                .find(|sim| Some(&sim.id) == settings.preferred_sim.as_ref())
                .map(|sim| sim.id.clone());
        }
    }
}

struct Connection {
    socket: WireSocket,
    forward: Option<Forward>,
    lan: Option<(Pin, LanAudioTarget)>,
    sequence: u32,
    checked_shizuku: bool,
}

#[derive(Debug)]
enum Failure {
    Lost(String),
    Rejected(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    request_id: String,
    ok: bool,
    data: Option<Value>,
    error: Option<String>,
}

impl Connection {
    fn open_adb(
        transport: Option<u32>,
        remembered: Option<&RememberedPhone>,
    ) -> Result<Self, String> {
        let forward = Forward::open_remembered(transport, remembered)?;
        let mut socket = forward.connect().map_err(|_| "CONTROL_CONNECTION_FAILED")?;
        wire::authenticate(&mut socket, forward.token(), 3, 0, 0)
            .map_err(|_| "CONTROL_AUTH_FAILED")?;
        Ok(Self {
            socket: WireSocket::Adb(socket),
            forward: Some(forward),
            lan: None,
            sequence: 0,
            checked_shizuku: false,
        })
    }

    fn open_lan(manager: &LanManager, peer: PhonePeer) -> Result<Self, String> {
        let tls = manager.identity()?.client(Some(peer.pin))?;
        let mut failure = "LAN_CONNECTION_FAILED".to_owned();
        for address in manager.candidates(peer) {
            let mut socket = match LanSocket::connect(address, tls.clone()) {
                Ok(socket) => socket,
                Err(error) => {
                    failure = error;
                    continue;
                }
            };
            socket
                .negotiate(3, 0, 0, None)
                .map_err(|_| "LAN_CONNECTION_FAILED")?;
            let mut bytes = [0; wire::MAX_PAYLOAD];
            let packet =
                wire::read_packet(&mut socket, &mut bytes).map_err(|_| "LAN_CONNECTION_FAILED")?;
            if packet.kind == wire::ERROR {
                return Err("CONTROL_ALREADY_CONNECTED".into());
            }
            let session = std::str::from_utf8(&bytes[..packet.length])
                .ok()
                .filter(|id| id.len() == 36 && Uuid::parse_str(id).is_ok())
                .filter(|_| packet.kind == wire::LINK_READY)
                .ok_or("UNSUPPORTED_CALL_PROTOCOL")?
                .to_owned();
            return Ok(Self {
                socket: WireSocket::Lan(Box::new(socket)),
                forward: None,
                lan: Some((
                    peer.pin,
                    LanAudioTarget {
                        address,
                        tls,
                        session,
                    },
                )),
                sequence: 0,
                checked_shizuku: false,
            });
        }
        Err(failure)
    }

    fn finish_setup(
        &mut self,
        ready: bool,
        peer: Option<&RememberedPhone>,
    ) -> Option<RememberedPhone> {
        if self.checked_shizuku {
            return None;
        }
        self.checked_shizuku = true;
        let forward = self.forward.as_ref()?;
        if !ready {
            forward.restore_shizuku();
        }
        forward.remember_phone(peer)
    }

    fn request(&mut self, command: &PhoneCommand, app: &AppHandle) -> Result<Value, Failure> {
        let request_id = Uuid::new_v4().to_string();
        let mut payload = serde_json::to_value(command)
            .map_err(|_| Failure::Rejected("INVALID_COMMAND".into()))?;
        payload["requestId"] = json!(request_id);
        if self.lan.is_some() && command.operation == Operation::CallGetState {
            if let Ok(name) = std::env::var("COMPUTERNAME") {
                payload["desktopName"] = json!(name);
            }
        }
        let bytes = serde_json::to_vec(&payload)
            .map_err(|_| Failure::Rejected("INVALID_COMMAND".into()))?;
        if bytes.len() > wire::MAX_PAYLOAD {
            return Err(Failure::Rejected("COMMAND_TOO_LARGE".into()));
        }
        self.sequence = self.sequence.wrapping_add(1);
        wire::write_packet(
            &mut self.socket,
            wire::CALL_COMMAND,
            self.sequence,
            0,
            &bytes,
        )
        .map_err(|_| Failure::Lost("CONTROL_RESPONSE_LOST".into()))?;
        let mut buffer = [0; wire::MAX_PAYLOAD];
        let mut events = Vec::new();
        for _ in 0..16 {
            let packet = wire::read_packet(&mut self.socket, &mut buffer)
                .map_err(|_| Failure::Lost("CONTROL_RESPONSE_LOST".into()))?;
            let body = &buffer[..packet.length];
            match packet.kind {
                wire::ERROR => return Err(Failure::Lost("CONTROL_ALREADY_CONNECTED".into())),
                wire::CALL_EVENT => {
                    if let Ok(value) = serde_json::from_slice::<Value>(body) {
                        events.push(value);
                    }
                }
                wire::CALL_REPLY if packet.sequence == self.sequence => {
                    let reply: Reply = serde_json::from_slice(body)
                        .map_err(|_| Failure::Lost("INVALID_CONTROL_REPLY".into()))?;
                    if reply.request_id != request_id {
                        return Err(Failure::Lost("INVALID_CONTROL_REPLY".into()));
                    }
                    if !reply.ok {
                        return Err(Failure::Rejected(
                            reply.error.unwrap_or_else(|| "TELECOM_ERROR".into()),
                        ));
                    }
                    for event in events {
                        let _ = app.emit("voks-call-event", event);
                    }
                    return Ok(reply.data.unwrap_or(Value::Null));
                }
                _ => return Err(Failure::Lost("INVALID_CONTROL_REPLY".into())),
            }
        }
        Err(Failure::Lost("INVALID_CONTROL_REPLY".into()))
    }
}

struct Work {
    command: WorkCommand,
    expires: Instant,
    reply: mpsc::SyncSender<Result<Value, String>>,
}

enum WorkCommand {
    Invoke(PhoneCommand),
    Hotkey(crate::hotkeys::Action),
}

#[derive(Clone)]
pub struct PhoneController {
    sender: mpsc::SyncSender<Work>,
    settings_path: PathBuf,
    settings: Arc<Mutex<PhoneSettings>>,
    snapshot: Arc<Mutex<PhoneSnapshot>>,
}

impl PhoneController {
    pub fn prepare(
        app: AppHandle,
        lan: Arc<LanManager>,
    ) -> Result<(Self, impl FnOnce() -> std::io::Result<()>), Box<dyn std::error::Error>> {
        let directory = app.path().app_local_data_dir()?;
        let settings_path = directory.join("phone-settings.json");
        let settings = Arc::new(Mutex::new(PhoneSettings::read(&settings_path)));
        let snapshot = Arc::new(Mutex::new(PhoneSnapshot::default()));
        let (sender, receiver) = mpsc::sync_channel(8);
        let peer_path = directory.join("wireless-peer.json");
        let remembered = std::fs::read(&peer_path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok());
        let mut worker = Worker {
            app,
            lan,
            receiver,
            settings: Arc::clone(&settings),
            published: Arc::clone(&snapshot),
            view: PhoneSnapshot::default(),
            connection: None,
            transport: None,
            remembered,
            peer_path,
            audio: None,
            diagnostics: directory.join("diagnostics"),
            retry: Duration::from_secs(1),
            resume: None,
            try_adb_until: None,
        };
        let controller = Self {
            sender,
            settings_path,
            settings,
            snapshot,
        };
        let start = move || {
            thread::Builder::new()
                .name("voks-phone".into())
                .spawn(move || worker.run())
                .map(drop)
        };
        Ok((controller, start))
    }

    pub fn snapshot(&self) -> PhoneSnapshot {
        self.snapshot.lock().expect("phone snapshot lock").clone()
    }

    pub fn recordable(&self, call_id: &str) -> bool {
        self.recordable_call().as_deref() == Some(call_id)
    }

    pub fn recordable_call(&self) -> Option<String> {
        let snapshot = self.snapshot.lock().ok()?;
        let call = active_pc_call(&snapshot.agent.as_ref()?.calls)?;
        snapshot.audio.as_ref().filter(|audio| audio.call_id == call.call_id && audio.phase == "RUNNING")
            .map(|audio| audio.call_id.clone())
    }

    pub fn tray_status(&self) -> u8 {
        let snapshot = self.snapshot.lock().expect("phone snapshot lock");
        let Some(agent) = &snapshot.agent else { return 0 };
        if ringing_call(&agent.calls).is_some() { return 2; }
        if agent.calls.iter().any(|call| matches!(call.state, CallState::Active | CallState::Holding)) {
            return 3;
        }
        1
    }

    pub fn call_hotkey(&self, action: crate::hotkeys::Action) -> Result<(), String> {
        self.request_command(WorkCommand::Hotkey(action)).map(drop)
    }

    pub fn settings(&self) -> PhoneSettings {
        self.settings.lock().expect("phone settings lock").clone()
    }

    pub fn save_settings(&self, settings: PhoneSettings) -> Result<(), String> {
        self.update_settings(move |next| {
            let transport = next.transport_id;
            let fallback = next.adb_fallback;
            *next = settings;
            next.transport_id = transport;
            next.adb_fallback = fallback;
        })
    }

    pub fn save_adb_settings(
        &self,
        transport_id: Option<u32>,
        fallback: bool,
    ) -> Result<(), String> {
        self.update_settings(|next| {
            next.transport_id = transport_id;
            next.adb_fallback = fallback;
        })
    }

    fn update_settings(&self, edit: impl FnOnce(&mut PhoneSettings)) -> Result<(), String> {
        let mut current = self.settings.lock().map_err(|_| "PHONE_SETTINGS_LOCK")?;
        let mut settings = current.clone();
        edit(&mut settings);
        if !settings.valid() {
            return Err("INVALID_PHONE_SETTINGS".into());
        }
        let directory = self.settings_path.parent().ok_or("PHONE_SETTINGS_PATH")?;
        let temporary = self.settings_path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(&settings).map_err(|_| "PHONE_SETTINGS_FORMAT")?;
        std::fs::create_dir_all(directory).map_err(|_| "PHONE_SETTINGS_WRITE")?;
        std::fs::write(&temporary, bytes).map_err(|_| "PHONE_SETTINGS_WRITE")?;
        std::fs::rename(temporary, &self.settings_path).map_err(|_| "PHONE_SETTINGS_WRITE")?;
        *current = settings;
        Ok(())
    }

    pub fn submit(&self, command: PhoneCommand) -> Result<Value, String> {
        self.request_command(WorkCommand::Invoke(command))
    }

    fn request_command(&self, command: WorkCommand) -> Result<Value, String> {
        let (reply, result) = mpsc::sync_channel(1);
        let work = Work {
            command,
            expires: Instant::now() + Duration::from_secs(4),
            reply,
        };
        self.sender.try_send(work).map_err(|_| "CONTROL_BUSY")?;
        result
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| "CONTROL_RESPONSE_LOST")?
    }
}

struct AudioAttempt {
    view: AudioView,
    started: bool,
    input_id: Option<String>,
    output_id: Option<String>,
}

struct InterruptedAudio {
    id: String,
    pin: Pin,
    muted: bool,
    until: Instant,
}

struct Worker {
    app: AppHandle,
    lan: Arc<LanManager>,
    receiver: mpsc::Receiver<Work>,
    settings: Arc<Mutex<PhoneSettings>>,
    published: Arc<Mutex<PhoneSnapshot>>,
    view: PhoneSnapshot,
    connection: Option<Connection>,
    transport: Option<u32>,
    remembered: Option<RememberedPhone>,
    peer_path: PathBuf,
    audio: Option<AudioAttempt>,
    diagnostics: PathBuf,
    retry: Duration,
    resume: Option<InterruptedAudio>,
    try_adb_until: Option<Instant>,
}

impl Worker {
    fn run(&mut self) {
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                self.poll();
                self.publish();
                let delay = if self.connection.is_some() {
                    self.retry = Duration::from_secs(1);
                    if self.view.agent.as_ref().is_some_and(|agent| {
                        agent.calls.iter().any(|call| {
                            !matches!(call.state, CallState::Disconnected | CallState::Error)
                        })
                    }) {
                        POLL
                    } else {
                        IDLE_POLL
                    }
                } else if self.view.connection_state == "PAIR_REQUIRED" {
                    Duration::from_secs(1)
                } else {
                    let delay = self.retry;
                    self.retry = (self.retry * 2).min(Duration::from_secs(20));
                    delay
                };
                next = Instant::now() + delay;
            }
            match self
                .receiver
                .recv_timeout(next.saturating_duration_since(Instant::now()))
            {
                Ok(work) => {
                    let result = if Instant::now() >= work.expires {
                        Err("COMMAND_EXPIRED".into())
                    } else {
                        match work.command {
                            WorkCommand::Invoke(command) => self.execute(command),
                            WorkCommand::Hotkey(action) => self
                                .hotkey_command(action)
                                .map_or(Ok(Value::Null), |command| self.execute(command)),
                        }
                    };
                    let _ = work.reply.try_send(result);
                    next = Instant::now();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn publish(&self) {
        if let Some(agent) = self.view.agent.as_ref().filter(|agent| !agent.calls.is_empty()) {
            let entries = agent.calls.iter().filter(|call| call.created_at > 0).map(|call| HistoryEntry {
                id: call.call_id.clone(),
                direction: call.direction.clone(),
                number: call.phone_number.clone(),
                name: call.contact_name.clone(),
                state: serde_json::to_value(&call.state).ok().and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "UNKNOWN".into()),
                created_at: call.created_at,
                connected_at: call.connected_at,
                ended_at: call.ended_at,
                cause: call.disconnect_cause.clone(),
            }).collect();
            if self.app.state::<Arc<Library>>().observe(entries).unwrap_or_default() {
                profile::notify(&self.app);
            }
        }
        let changed = self.published.lock().is_ok_and(|mut snapshot| {
            snapshot.control_rtt_ms = self.view.control_rtt_ms;
            if *snapshot == self.view {
                false
            } else {
                self.sound_changes(&snapshot);
                *snapshot = self.view.clone();
                true
            }
        });
        if changed {
            let _ = self.app.emit("voks-phone", &self.view);
            let phone = self.app.state::<PhoneController>();
            crate::desktop_runtime::tray_phone(&self.app, phone.tray_status());
        }
    }

    fn sound_changes(&self, previous: &PhoneSnapshot) {
        let engine = self.app.state::<Arc<SoundEngine>>();
        let (before, after) = match (&previous.agent, &self.view.agent) {
            (None, Some(_)) => { engine.play(SoundEvent::PhoneConnected); return; }
            (Some(_), None) => { engine.play(SoundEvent::PhoneDisconnected); return; }
            (Some(before), Some(after)) => (&before.calls, &after.calls),
            _ => return,
        };
        for call in after {
            let old = before.iter().find(|item| item.call_id == call.call_id);
            let event = match (&call.state, old.map(|item| &item.state)) {
                (CallState::Dialing | CallState::Connecting, None) if call.direction == "OUTGOING" => Some(SoundEvent::Outgoing),
                (CallState::Active, Some(CallState::Ringing | CallState::Connecting | CallState::Dialing)) => Some(SoundEvent::Connected),
                (CallState::Disconnecting | CallState::Disconnected, Some(CallState::Active | CallState::Holding | CallState::Dialing | CallState::Connecting)) => Some(SoundEvent::Ended),
                (CallState::Error, Some(state)) if *state != CallState::Error => Some(SoundEvent::Error),
                _ => None,
            };
            if let Some(event) = event { engine.play(event); }
        }
    }

    fn poll(&mut self) {
        let settings = self.settings.lock().expect("phone settings lock").clone();
        if self.transport != settings.transport_id {
            self.lost(None);
            self.transport = settings.transport_id;
        }
        if self
            .connection
            .as_ref()
            .is_some_and(|connection| match &connection.lan {
                Some((pin, _)) => self.lan.peer().is_none_or(|peer| &peer.pin != pin),
                None => !settings.adb_fallback,
            })
        {
            self.resume = None;
            self.lost(None);
        }
        if self.connection.is_none() {
            let peer = self.lan.peer();
            if peer.is_none() && !settings.adb_fallback {
                self.view.connection_state = "PAIR_REQUIRED";
                self.view.error = None;
                return;
            }
            self.view.connection_state = if self.view.last_connected_at.is_some() {
                "RECONNECTING"
            } else {
                "CONNECTING"
            };
            self.publish();
            let prefer_adb = settings.adb_fallback
                && self
                    .try_adb_until
                    .is_some_and(|until| until > Instant::now());
            let mut connected = peer
                .filter(|_| !prefer_adb)
                .ok_or_else(|| "LAN_PAIR_REQUIRED".into())
                .and_then(|peer| Connection::open_lan(&self.lan, peer));
            if connected.is_err() && settings.adb_fallback {
                let backup = Connection::open_adb(self.transport, self.remembered.as_ref());
                if backup.is_ok() || peer.is_none() {
                    connected = backup;
                }
            }
            match connected {
                Ok(connection) => self.connection = Some(connection),
                Err(error) => {
                    self.lost(Some(error));
                    return;
                }
            }
        }
        let begun = Instant::now();
        let state = self
            .request(&PhoneCommand::new(Operation::CallGetState))
            .and_then(|value| {
                serde_json::from_value::<Agent>(value)
                    .ok()
                    .filter(|agent| agent.protocol_version == 2)
                    .ok_or_else(|| "UNSUPPORTED_CALL_PROTOCOL".into())
            });
        let agent = match state {
            Ok(agent) => agent,
            Err(error) => {
                self.lost(Some(error));
                return;
            }
        };
        if self.view.transport.is_none() {
            self.view.last_connected_at = Some(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            );
        }
        self.view.transport = Some(
            if self
                .connection
                .as_ref()
                .is_some_and(|connection| connection.lan.is_some())
            {
                "LAN_TLS"
            } else {
                "WIRELESS_ADB"
            },
        );
        self.view.connection_state = "READY";
        self.view.control_rtt_ms = Some(begun.elapsed().as_millis() as u64);
        if let Some(connection) = self.connection.as_mut() {
            if let Some((pin, target)) = &connection.lan {
                if self
                    .lan
                    .peer()
                    .is_some_and(|known| known.address != target.address)
                {
                    let _ = self.lan.identity().and_then(|identity| {
                        identity.set_peer(Some(PhonePeer {
                            pin: *pin,
                            address: target.address,
                        }))
                    });
                }
            }
            if let Some(phone) =
                connection.finish_setup(agent.shizuku_ready, self.remembered.as_ref())
            {
                if self.remembered.as_ref() != Some(&phone) {
                    self.save_peer(&phone);
                    self.remembered = Some(phone);
                }
            }
        }
        self.restore_interrupted(&settings, &agent);
        if self.connection.is_none() {
            return;
        }
        if settings.auto_bridge
            && settings.auto_phone_calls
            && agent.shizuku_ready
            && self.audio.is_none()
            && !agent
                .calls
                .iter()
                .any(|call| call.audio_target == Target::Pc)
        {
            if let Some(call) = agent
                .calls
                .iter()
                .find(|call| call.state == CallState::Active && call.automatic_phone_audio)
            {
                let mut target = PhoneCommand::new(Operation::CallSetAudioTarget);
                target.call_id = Some(call.call_id.clone());
                target.target = Some(Target::Pc);
                target.muted = Some(!settings.mic_on_start);
                if self.request(&target).is_err() && self.connection.is_none() {
                    return;
                }
            }
        }
        self.sync_audio(&settings, &agent);
        if settings.adb_fallback
            && self
                .connection
                .as_ref()
                .is_some_and(|link| link.lan.is_some())
            && self
                .audio
                .as_ref()
                .and_then(|audio| audio.view.error.as_deref())
                .is_some_and(|code| {
                    matches!(
                        code,
                        "LAN_CONNECTION_FAILED"
                            | "LAN_CONNECTION_TIMEOUT"
                            | "LAN_AUDIO_CONNECTION_FAILED"
                    )
                })
        {
            self.view.agent = Some(agent);
            self.try_adb_until = Some(Instant::now() + Duration::from_secs(25));
            self.lost(Some("LAN_AUDIO_CONNECTION_FAILED".into()));
            return;
        }
        self.sync_incoming(&agent.calls);
        self.view.agent = Some(agent);
        self.view.error = None;
    }

    fn restore_interrupted(&mut self, settings: &PhoneSettings, agent: &Agent) {
        let Some(resume) = self.resume.take() else {
            return;
        };
        if !settings.resume_audio
            || !settings.auto_bridge
            || !agent.shizuku_ready
            || Instant::now() >= resume.until
        {
            return;
        }
        let Some(link) = self.connection.as_ref() else {
            return;
        };
        let same = link.lan.as_ref().is_some_and(|(pin, _)| *pin == resume.pin)
            || (self
                .try_adb_until
                .is_some_and(|until| until > Instant::now())
                && link.forward.is_some()
                && self.remembered.is_some());
        if !same
            || !agent
                .calls
                .iter()
                .any(|call| call.call_id == resume.id && call.state == CallState::Active)
        {
            return;
        }
        let mut target = PhoneCommand::new(Operation::CallSetAudioTarget);
        target.call_id = Some(resume.id);
        target.target = Some(Target::Pc);
        target.muted = Some(resume.muted);
        let _ = self.request(&target);
    }

    fn save_peer(&self, phone: &RememberedPhone) {
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            if let Some(directory) = self.peer_path.parent() {
                std::fs::create_dir_all(directory)?;
            }
            let temporary = self.peer_path.with_extension("json.tmp");
            std::fs::write(&temporary, serde_json::to_vec(phone)?)?;
            std::fs::rename(temporary, &self.peer_path)?;
            Ok(())
        })();
        let _ = result;
    }

    fn lost(&mut self, error: Option<String>) {
        if error.is_some() {
            if let (Some((pin, _)), Some(audio)) = (
                self.connection.as_ref().and_then(|link| link.lan.as_ref()),
                self.audio.as_ref(),
            ) {
                self.resume = Some(InterruptedAudio {
                    id: audio.view.call_id.clone(),
                    pin: *pin,
                    muted: audio.view.muted,
                    until: Instant::now() + Duration::from_secs(35),
                });
            }
        } else {
            self.resume = None;
        }
        self.release_audio(if error.is_some() {
            BridgeEnd::LinkLost
        } else {
            BridgeEnd::RouteChanged
        });
        self.app.state::<Arc<SoundEngine>>().ring(None);
        incoming::observe(&self.app, None, |_| CallPresence::Offline);
        self.view.agent = None;
        self.view.audio = None;
        self.view.transport = None;
        self.view.control_rtt_ms = None;
        self.view.connection_state = if self.view.last_connected_at.is_some() {
            "RECONNECTING"
        } else {
            "UNAVAILABLE"
        };
        self.view.error = error;
        self.connection = None;
    }

    fn request(&mut self, command: &PhoneCommand) -> Result<Value, String> {
        let connection = self.connection.as_mut().ok_or("CONTROL_NOT_CONNECTED")?;
        match connection.request(command, &self.app) {
            Ok(value) => Ok(value),
            Err(Failure::Rejected(error)) => Err(error),
            Err(Failure::Lost(error)) => {
                self.lost(Some(error.clone()));
                Err(error)
            }
        }
    }

    fn execute(&mut self, mut command: PhoneCommand) -> Result<Value, String> {
        let agent = self.view.agent.as_ref().ok_or("CONTROL_NOT_CONNECTED")?;
        let settings = self.settings.lock().expect("phone settings lock").clone();
        if self.transport != settings.transport_id {
            return Err("CONTROL_NOT_CONNECTED".into());
        }
        command.supplied(&settings, agent);
        let owns_audio = self
            .audio
            .as_ref()
            .is_some_and(|audio| Some(&audio.view.call_id) == command.call_id.as_ref());
        if owns_audio && command.operation == Operation::AudioSetMute && command.muted == Some(true)
        {
            self.app.state::<BridgeManager>().set_mute(true);
        }
        let result = self.request(&command)?;
        match command.operation {
            Operation::AudioSetMute if owns_audio => {
                self.app
                    .state::<BridgeManager>()
                    .set_mute(command.muted.unwrap_or(true));
            }
            Operation::CallSetAudioTarget if owns_audio => {
                if command.target == Some(Target::Phone)
                    || self
                        .audio
                        .as_ref()
                        .is_some_and(|audio| audio.view.phase == "ERROR")
                {
                    self.release_audio(BridgeEnd::RouteChanged);
                }
            }
            _ => {}
        }
        let sound = match command.operation {
            Operation::CallAnswer => Some(SoundEvent::Answered),
            Operation::CallReject => Some(SoundEvent::Rejected),
            Operation::CallSendDtmf => Some(SoundEvent::Digit),
            Operation::AudioSetMute => command.muted.map(|muted| if muted { SoundEvent::MicOff } else { SoundEvent::MicOn }),
            _ => None,
        };
        if let Some(sound) = sound { self.app.state::<Arc<SoundEngine>>().play(sound); }
        Ok(result)
    }

    fn hotkey_command(&self, action: crate::hotkeys::Action) -> Option<PhoneCommand> {
        use crate::hotkeys::Action;
        let calls = &self.view.agent.as_ref()?.calls;
        let (call, operation) = match action {
            Action::Answer | Action::Reject => {
                return Some(PhoneCommand::incoming_response(ringing_call(calls)?.call_id.clone(), action == Action::Answer));
            }
            Action::Hangup => (calls.iter().find(|call| call.can_control && call.state == CallState::Active)?, Operation::CallHangup),
            Action::Mute => (calls.iter().find(|call| call.can_control && call.state == CallState::Active)?, Operation::AudioSetMute),
            _ => return None,
        };
        let mut command = PhoneCommand::new(operation);
        command.call_id = Some(call.call_id.clone());
        if action == Action::Mute {
            let audio = self.view.audio.as_ref().filter(|audio| audio.call_id == call.call_id && audio.phase == "RUNNING")?;
            command.muted = Some(!audio.muted);
        }
        Some(command)
    }

    fn release_audio(&mut self, reason: BridgeEnd) {
        if let Some(current) = self.audio.take() {
            if current.started {
                self.app
                    .state::<BridgeManager>()
                    .stop_for_call(&current.view.call_id, reason);
            }
            self.emit_audio("AUDIO_BRIDGE_STOPPED", &current.view.call_id, None);
        }
        self.view.audio = None;
    }

    fn sync_audio(&mut self, settings: &PhoneSettings, agent: &Agent) {
        let call = active_pc_call(&agent.calls);
        if let Some(audio) = self.audio.as_ref().filter(|audio| {
            call.is_none_or(|call| audio.view.call_id != call.call_id)
                || audio.input_id != settings.input_id
                || audio.output_id != settings.output_id
        }) {
            self.release_audio(release_reason(&agent.calls, &audio.view.call_id));
        }
        let Some(call) = call else {
            return;
        };
        let bridge = self.app.state::<BridgeManager>();
        if self.audio.is_none() {
            if bridge.active() {
                return;
            }
            let start = if !agent.shizuku_ready {
                Err("SHIZUKU_UNAVAILABLE".into())
            } else {
                self.start_audio(&bridge, settings, call)
            };
            let started = start.is_ok();
            self.audio = Some(AudioAttempt {
                started,
                input_id: settings.input_id.clone(),
                output_id: settings.output_id.clone(),
                view: AudioView {
                    call_id: call.call_id.clone(),
                    phase: if started { "CONNECTING" } else { "ERROR" },
                    error: start.err(),
                    muted: call.muted,
                },
            });
            if let Some(error) = self
                .audio
                .as_ref()
                .and_then(|audio| audio.view.error.as_deref())
            {
                self.emit_audio("AUDIO_BRIDGE_FAILED", &call.call_id, Some(error));
            }
        }
        let current = self.audio.as_mut().expect("audio attempt");
        if current.started {
            let stats = bridge.snapshot();
            let before = current.view.phase;
            current.view.phase = match stats.phase {
                "RUNNING" => "RUNNING",
                "ERROR" | "STOPPED" => "ERROR",
                _ => "CONNECTING",
            };
            current.view.error = stats.message.filter(|_| current.view.phase == "ERROR");
            current.view.muted = stats.muted;
            if stats.phase == "RUNNING" {
                bridge.update_call_levels(&call.call_id, settings.rx_gain, settings.tx_gain, settings.mic_processing);
            }
            if before != current.view.phase {
                if current.view.phase == "RUNNING" {
                    if let Some(input) = bridge.recording_input(&call.call_id) {
                        self.app.state::<Arc<Recorder>>().offer(input);
                    }
                }
                let event = if current.view.phase == "RUNNING" {
                    "AUDIO_BRIDGE_STARTED"
                } else {
                    "AUDIO_BRIDGE_FAILED"
                };
                let _ = self.app.emit(
                    "voks-call-event",
                    json!({"type": event, "callId": call.call_id, "error": current.view.error}),
                );
            }
        }
        self.view.audio = Some(current.view.clone());
    }

    fn start_audio(
        &self,
        bridge: &BridgeManager,
        settings: &PhoneSettings,
        call: &Call,
    ) -> Result<(), String> {
        let devices = audio::endpoints()?;
        if settings
            .input_id
            .as_ref()
            .is_some_and(|id| !devices.inputs.iter().any(|entry| &entry.id == id))
        {
            return Err("SAVED_MICROPHONE_UNAVAILABLE".into());
        }
        if settings
            .output_id
            .as_ref()
            .is_some_and(|id| !devices.outputs.iter().any(|entry| &entry.id == id))
        {
            return Err("SAVED_HEADPHONES_UNAVAILABLE".into());
        }
        self.app.state::<WindowsAudio>().stop_meter();
        bridge.start(
            BridgeOptions {
                transport_id: self.transport,
                input_id: settings.input_id.clone(),
                output_id: settings.output_id.clone(),
                backend: 1,
                rate: 48_000,
                isolate: true,
                call_id: Some(call.call_id.clone()),
                initial_muted: Some(call.muted),
                rx_gain: Some(settings.rx_gain),
                tx_gain: Some(settings.tx_gain),
                processing: settings.mic_processing,
                lan: self
                    .connection
                    .as_ref()
                    .and_then(|link| link.lan.as_ref().map(|(_, target)| target.clone())),
            },
            &self.diagnostics,
        )
    }

    fn emit_audio(&self, event: &str, id: &str, error: Option<&str>) {
        let _ = self.app.emit(
            "voks-call-event",
            json!({"type": event, "callId": id, "error": error}),
        );
    }

    fn sync_incoming(&self, calls: &[Call]) {
        let ringing = ringing_call(calls);
        let prefs = self.app.state::<Arc<Library>>().preferences();
        incoming::observe(
            &self.app,
            ringing.filter(|_| prefs.notifications).map(|call| Caller {
                call_id: call.call_id.clone(),
                name: call.contact_name.clone(),
                number: call.phone_number.clone(),
                hidden_number: call.hidden_number,
            }),
            |id| match calls.iter().find(|call| call.call_id == id).map(|call| &call.state) {
                Some(CallState::Active | CallState::Holding | CallState::Disconnecting) => CallPresence::Connected,
                Some(CallState::Ringing | CallState::Connecting | CallState::Dialing) => CallPresence::Waiting,
                _ => CallPresence::Ended,
            },
        );
        self.app.state::<Arc<SoundEngine>>()
            .ring(ringing.filter(|_| prefs.notifications).map(|call| call.call_id.as_str()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verification_reply(connection: &mut Connection, command: &Value) -> Reply {
        connection.sequence += 1;
        let body = serde_json::to_vec(command).unwrap();
        wire::write_packet(&mut connection.socket, wire::CALL_COMMAND, connection.sequence, 0, &body)
            .expect("send acceptance probe");
        let mut bytes = [0; wire::MAX_PAYLOAD];
        for _ in 0..16 {
            let packet = wire::read_packet(&mut connection.socket, &mut bytes)
                .expect("read acceptance response");
            if packet.kind == wire::CALL_EVENT {
                continue;
            }
            assert_eq!(packet.kind, wire::CALL_REPLY);
            assert_eq!(packet.sequence, connection.sequence);
            let reply: Reply = serde_json::from_slice(&bytes[..packet.length]).unwrap();
            assert_eq!(Some(reply.request_id.as_str()), command["requestId"].as_str());
            return reply;
        }
        panic!("no command reply");
    }

    #[test]
    #[ignore = "requires an idle paired local Agent with Desktop closed"]
    fn paired_lan_rejects_stale_audio_and_avoids_repeating_dial() {
        let directory = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("dev.voks.desktop");
        assert!(directory.join("lan-identity.dpapi").is_file(), "pair Desktop first");
        let manager = LanManager::new(&directory);
        let peer = manager.peer().expect("paired local Agent");

        let prior = Connection::open_lan(&manager, peer).expect("open first LAN session");
        let stale = prior.lan.as_ref().unwrap().1.clone();
        let _ = prior.socket.raw().shutdown(std::net::Shutdown::Both);
        drop(prior);

        let until = Instant::now() + Duration::from_secs(8);
        let mut connection = loop {
            match Connection::open_lan(&manager, peer) {
                Ok(connection) => break connection,
                Err(error) if error == "CONTROL_ALREADY_CONNECTED" && Instant::now() < until => {
                    thread::sleep(Duration::from_millis(150));
                }
                Err(error) => panic!("open replacement control session: {error}"),
            }
        };
        assert!(connection.lan.as_ref().unwrap().1.session != stale.session);
        let state = verification_reply(
            &mut connection,
            &json!({"type": "CALL_GET_STATE", "requestId": Uuid::new_v4().to_string()}),
        );
        assert!(state.ok, "Agent status unavailable");
        let state = state.data.unwrap();
        let calls = state["calls"].as_array().expect("Agent call status");
        assert!(calls.iter().all(|call| matches!(
            call["state"].as_str(),
            Some("DISCONNECTED" | "ERROR")
        )), "leave the phone idle for this test");

        {
            let mut socket = LanSocket::connect(stale.address, stale.tls).expect("open audio probe");
            socket.negotiate(1, 2, 48_000, Some(&stale.session)).unwrap();
            let call_id = Uuid::new_v4().to_string();
            wire::write_packet(&mut socket, wire::CALL_BIND, 0, 0, call_id.as_bytes()).unwrap();
            let mut bytes = [0; wire::MAX_PAYLOAD];
            let packet = wire::read_packet(&mut socket, &mut bytes).unwrap();
            assert_eq!(packet.kind, wire::ERROR);
            assert_eq!(&bytes[..packet.length], b"CALL_NOT_ACTIVE_FOR_PC");
            println!("Old session with synthetic call ID rejected.");
        }

        // A non-dialable value exercises the shared dial receipt without placing a call.
        let mut dial = json!({
            "type": "CALL_DIAL",
            "requestId": Uuid::new_v4().to_string(),
            "number": "invalid",
        });
        for _ in 0..2 {
            let reply = verification_reply(&mut connection, &dial);
            assert!(!reply.ok);
            assert_eq!(reply.error.as_deref(), Some("INVALID_NUMBER"));
        }
        dial["number"] = json!("also-invalid");
        let conflict = verification_reply(&mut connection, &dial);
        assert!(!conflict.ok);
        assert_eq!(conflict.error.as_deref(), Some("REQUEST_ID_CONFLICT"));
        println!("Repeated invalid dial reused its receipt; changed parameters were rejected.");
    }

    fn call(state: &str, target: &str, id: &str) -> Call {
        serde_json::from_value(json!({
            "callId": id, "direction": "OUTGOING", "state": state, "createdAt": 0,
            "hiddenNumber": false, "canHold": true, "canControl": true,
            "selectAccount": false, "audioTarget": target, "muted": true,
            "audioBridgeState": "STOPPED", "automaticPhoneAudio": false
        }))
        .unwrap()
    }

    #[test]
    fn audio_does_not_start_during_dialing_or_for_a_held_or_handset_call() {
        let mut calls = vec![
            call("DIALING", "PC", "dialing"),
            call("HOLDING", "PC", "held"),
            call("ACTIVE", "PHONE", "handset"),
        ];
        assert!(active_pc_call(&calls).is_none());
        calls.push(call("ACTIVE", "PC", "connected"));
        assert_eq!(
            active_pc_call(&calls).map(|call| call.call_id.as_str()),
            Some("connected")
        );
    }

    #[test]
    fn recording_distinguishes_hangup_from_handset_and_hold() {
        let calls = [
            call("DISCONNECTING", "PC", "finished"),
            call("ACTIVE", "PHONE", "handset"),
            call("HOLDING", "PC", "held"),
        ];
        assert_eq!(release_reason(&calls, "finished"), BridgeEnd::CallEnded);
        assert_eq!(release_reason(&calls, "removed"), BridgeEnd::CallEnded);
        assert_eq!(release_reason(&calls, "handset"), BridgeEnd::RouteChanged);
        assert_eq!(release_reason(&calls, "held"), BridgeEnd::RouteChanged);
    }

    #[test]
    fn incoming_window_is_only_requested_while_the_call_rings() {
        let mut incoming = call("RINGING", "PHONE", "incoming");
        assert!(ringing_call(std::slice::from_ref(&incoming)).is_some());
        incoming.can_control = false;
        assert!(ringing_call(std::slice::from_ref(&incoming)).is_none());
        incoming.can_control = true;
        for state in [CallState::Active, CallState::Disconnecting, CallState::Disconnected] {
            incoming.state = state;
            assert!(ringing_call(std::slice::from_ref(&incoming)).is_none());
        }
    }

    #[test]
    fn command_obeys_the_microphone_setting_and_recovers_to_phone_without_shizuku() {
        let mut settings = PhoneSettings::default();
        let mut agent = Agent {
            model: None,
            android_release: None,
            protocol_version: 2,
            dialer_role: true,
            phone_permission: true,
            contacts_permission: false,
            shizuku_ready: true,
            sim_accounts: vec![],
            calls: vec![],
        };
        let mut answer = PhoneCommand::new(Operation::CallAnswer);
        answer.supplied(&settings, &agent);
        assert_eq!(answer.muted, Some(true));
        assert!(answer.target == Some(Target::Pc));
        settings.mic_on_start = true;
        agent.shizuku_ready = false;
        answer.supplied(&settings, &agent);
        assert_eq!(answer.muted, Some(false));
        assert!(answer.target == Some(Target::Phone));
    }
}
