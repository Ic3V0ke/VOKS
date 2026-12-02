use crate::audio;
use rodio::buffer::SamplesBuffer;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Manager, State};
use uuid::Uuid;

const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_SECONDS: usize = 30;
const MAX_IMPORTS: usize = 32;
const MAX_EFFECTS: usize = 4;
const RING_PERIOD: Duration = Duration::from_secs(3);

struct Builtin {
    id: &'static str,
    title: &'static str,
    pack: &'static str,
    file: &'static str,
    bytes: &'static [u8],
}

include!("../../sounds/catalog.rs");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Button,
    Section,
    MenuOpen,
    MenuClose,
    ToggleOn,
    ToggleOff,
    Digit,
    Pin,
    Unpin,
    Success,
    Error,
    PhoneConnected,
    PhoneDisconnected,
    Incoming,
    Outgoing,
    Connected,
    Answered,
    Rejected,
    Ended,
    RecordStart,
    RecordStop,
    MicOff,
    MicOn,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct EventDefinition {
    id: Event,
    label: &'static str,
    default_clip: &'static str,
}

macro_rules! event {
    ($id:ident, $label:literal, $clip:literal) => {
        EventDefinition {
            id: Event::$id,
            label: $label,
            default_clip: $clip,
        }
    };
}

const EVENTS: &[EventDefinition] = &[
    event!(Button, "Обычная кнопка", "kenney-interface/click_001"),
    event!(
        Section,
        "Переключение раздела",
        "kenney-interface/select_008"
    ),
    event!(MenuOpen, "Открытие меню", "kenney-interface/open_001"),
    event!(MenuClose, "Закрытие меню", "kenney-interface/close_001"),
    event!(
        ToggleOn,
        "Включение переключателя",
        "kenney-interface/toggle_003"
    ),
    event!(
        ToggleOff,
        "Выключение переключателя",
        "kenney-interface/toggle_004"
    ),
    event!(Digit, "Цифровая клавиша", "kenney-interface/tick_001"),
    event!(Pin, "Закрепление контакта", "kenney-interface/glass_002"),
    event!(Unpin, "Открепление контакта", "kenney-ui/mouserelease1"),
    event!(Success, "Успешное действие", "kde-ocean/outcome-success"),
    event!(Error, "Ошибка", "kde-ocean/outcome-failure"),
    event!(
        PhoneConnected,
        "Подключение телефона",
        "kde-ocean/device-added"
    ),
    event!(
        PhoneDisconnected,
        "Отключение телефона",
        "kde-ocean/device-removed"
    ),
    event!(Incoming, "Входящий звонок", "kde-ocean/phone-incoming-call"),
    event!(
        Outgoing,
        "Начало исходящего вызова",
        "kde-ocean/message-new-email"
    ),
    event!(
        Connected,
        "Соединение с собеседником",
        "kde-ocean/service-login"
    ),
    event!(Answered, "Принятие звонка", "kenney-interface/select_007"),
    event!(Rejected, "Отклонение звонка", "kenney-interface/back_003"),
    event!(Ended, "Завершение звонка", "kde-ocean/service-logout"),
    event!(RecordStart, "Начало записи", "kenney-interface/glass_001"),
    event!(RecordStop, "Завершение записи", "kenney-interface/back_001"),
    event!(
        MicOff,
        "Выключение микрофона",
        "kenney-interface/toggle_004"
    ),
    event!(MicOn, "Включение микрофона", "kenney-interface/toggle_003"),
];

#[derive(Clone, Serialize, Deserialize)]
struct Imported {
    id: Uuid,
    name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Preferences {
    enabled: bool,
    volume: u8,
    assignments: BTreeMap<Event, String>,
    imports: Vec<Imported>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 32,
            assignments: BTreeMap::new(),
            imports: Vec::new(),
        }
    }
}

impl Preferences {
    fn clip(&self, event: Event) -> &str {
        self.assignments
            .get(&event)
            .map(String::as_str)
            .unwrap_or_else(|| {
                EVENTS
                    .iter()
                    .find(|entry| entry.id == event)
                    .map_or("", |entry| entry.default_clip)
            })
    }

    fn known(&self, id: &str) -> bool {
        id.is_empty()
            || BUILT_INS.iter().any(|entry| entry.id == id)
            || user_id(id).is_some_and(|id| self.imports.iter().any(|entry| entry.id == id))
    }
}

#[derive(Clone, Default, PartialEq)]
struct Output {
    device: Option<String>,
    ringing: Option<String>,
    ring_volume: f32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClipView {
    id: String,
    title: String,
    pack: &'static str,
    file: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundView {
    enabled: bool,
    volume: u8,
    assignments: BTreeMap<Event, String>,
    clips: Vec<ClipView>,
    events: &'static [EventDefinition],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundEdit {
    enabled: Option<bool>,
    volume: Option<u8>,
    event: Option<Event>,
    clip: Option<String>,
    #[serde(default)]
    reset_assignments: bool,
}

enum Request {
    Wake,
    Play(Event),
    Preview(Event, String, mpsc::SyncSender<Result<(), String>>),
}

pub struct SoundEngine {
    directory: PathBuf,
    prefs: Arc<Mutex<Preferences>>,
    output: Arc<Mutex<Output>>,
    recording: AtomicBool,
    sender: mpsc::SyncSender<Request>,
}

impl SoundEngine {
    pub fn open(directory: PathBuf) -> Self {
        let prefs = fs::read(directory.join("sounds-v1.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Preferences>(&bytes).ok())
            .filter(|prefs| prefs.volume <= 100 && prefs.imports.len() <= MAX_IMPORTS)
            .unwrap_or_default();
        let prefs = Arc::new(Mutex::new(prefs));
        let output = Arc::new(Mutex::new(Output::default()));
        let (sender, receiver) = mpsc::sync_channel(24);
        let worker_prefs = Arc::clone(&prefs);
        let worker_output = Arc::clone(&output);
        let folder = directory.join("sounds");
        let _ = std::thread::Builder::new()
            .name("voks-sounds".into())
            .spawn(move || playback(receiver, worker_prefs, worker_output, folder));
        Self {
            directory,
            prefs,
            output,
            recording: AtomicBool::new(false),
            sender,
        }
    }

    pub fn play(&self, event: Event) {
        let _ = self.sender.try_send(Request::Play(event));
    }

    pub fn output(&self, device: Option<String>, ring_volume: f32) {
        let mut current = self.output.lock().expect("sound output");
        if current.device != device || current.ring_volume != ring_volume {
            current.device = device;
            current.ring_volume = ring_volume;
            drop(current);
            let _ = self.sender.try_send(Request::Wake);
        }
    }

    pub fn ring(&self, ringing: Option<&str>) {
        let mut current = self.output.lock().expect("sound output");
        if current.ringing.as_deref() != ringing {
            current.ringing = ringing.map(str::to_owned);
            drop(current);
            let _ = self.sender.try_send(Request::Wake);
        }
    }

    pub fn recording(&self, active: bool) {
        if self.recording.swap(active, Ordering::Relaxed) != active {
            self.play(if active {
                Event::RecordStart
            } else {
                Event::RecordStop
            });
        }
    }

    fn view(&self) -> SoundView {
        let prefs = self.prefs.lock().expect("sound settings");
        SoundView {
            enabled: prefs.enabled,
            volume: prefs.volume,
            assignments: EVENTS
                .iter()
                .map(|event| (event.id, prefs.clip(event.id).to_owned()))
                .collect(),
            clips: BUILT_INS
                .iter()
                .map(|entry| ClipView {
                    id: entry.id.to_owned(),
                    title: entry.title.to_owned(),
                    pack: entry.pack,
                    file: entry.file.to_owned(),
                })
                .chain(prefs.imports.iter().map(|entry| ClipView {
                    id: format!("local:{}", entry.id),
                    title: entry.name.clone(),
                    pack: "Мои файлы",
                    file: entry.name.clone(),
                }))
                .collect(),
            events: EVENTS,
        }
    }

    fn persist(
        &self,
        edit: impl FnOnce(&mut Preferences) -> Result<(), String>,
    ) -> Result<SoundView, String> {
        let mut settings = self.prefs.lock().map_err(|_| "SOUND_SETTINGS_BUSY")?;
        let mut next = settings.clone();
        edit(&mut next)?;
        let temporary = self.directory.join("sounds-v1.json.tmp");
        let destination = self.directory.join("sounds-v1.json");
        let bytes = serde_json::to_vec_pretty(&next).map_err(|_| "SOUND_SETTINGS_WRITE")?;
        fs::create_dir_all(&self.directory).map_err(|_| "SOUND_SETTINGS_WRITE")?;
        fs::write(&temporary, bytes)
            .and_then(|_| fs::rename(&temporary, destination))
            .map_err(|_| "SOUND_SETTINGS_WRITE")?;
        *settings = next;
        drop(settings);
        let _ = self.sender.try_send(Request::Wake);
        Ok(self.view())
    }

    fn update(&self, change: SoundEdit) -> Result<SoundView, String> {
        self.persist(|prefs| {
            if let Some(enabled) = change.enabled {
                prefs.enabled = enabled;
            }
            if let Some(volume) = change.volume {
                prefs.volume = volume.min(100);
            }
            if change.reset_assignments {
                prefs.assignments.clear();
            }
            if let Some(event) = change.event {
                let clip = change.clip.ok_or("SOUND_UNKNOWN")?;
                if !prefs.known(&clip) {
                    return Err("SOUND_UNKNOWN".into());
                }
                prefs.assignments.insert(event, clip);
            }
            Ok(())
        })
    }

    fn import(&self, path: &Path) -> Result<(SoundView, String), String> {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["wav", "ogg", "oga", "mp3"]
                    .iter()
                    .any(|allowed| ext.eq_ignore_ascii_case(allowed))
            })
        {
            return Err("SOUND_FORMAT".into());
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("SOUND_FORMAT")?;
        let bytes = bounded_read(path)?;
        decode(&bytes)?;
        let id = Uuid::new_v4();
        let folder = self.directory.join("sounds");
        fs::create_dir_all(&folder).map_err(|_| "SOUND_IMPORT_WRITE")?;
        let stored = folder.join(id.to_string());
        fs::write(&stored, bytes).map_err(|_| "SOUND_IMPORT_WRITE")?;
        let result = self.persist(|prefs| {
            if prefs.imports.len() >= MAX_IMPORTS {
                return Err("SOUND_LIBRARY_FULL".into());
            }
            prefs.imports.push(Imported {
                id,
                name: name.chars().take(100).collect(),
            });
            Ok(())
        });
        if result.is_err() {
            let _ = fs::remove_file(stored);
        }
        result.map(|view| (view, format!("local:{id}")))
    }

    fn preview(&self, event: Event, clip: String) -> Result<(), String> {
        if clip.is_empty() || !self.prefs.lock().expect("sound settings").known(&clip) {
            return Err("SOUND_UNKNOWN".into());
        }
        let (send, receive) = mpsc::sync_channel(1);
        self.sender
            .try_send(Request::Preview(event, clip, send))
            .map_err(|_| "SOUND_BUSY")?;
        receive
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "SOUND_BUSY")?
    }
}

fn user_id(id: &str) -> Option<Uuid> {
    Uuid::parse_str(id.strip_prefix("local:")?).ok()
}

fn bounded_read(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| "SOUND_MISSING")?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "SOUND_MISSING")?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("SOUND_TOO_LARGE".into());
    }
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<SamplesBuffer, String> {
    let source = Decoder::try_from(Cursor::new(bytes.to_vec())).map_err(|_| "SOUND_FORMAT")?;
    let channels = source.channels();
    let rate = source.sample_rate();
    if channels.get() > 2 || !(8_000..=192_000).contains(&rate.get()) {
        return Err("SOUND_FORMAT".into());
    }
    let max = MAX_SECONDS * usize::from(channels.get()) * rate.get() as usize;
    let samples: Vec<_> = source.take(max + 1).collect();
    if samples.len() > max {
        return Err("SOUND_TOO_LONG".into());
    }
    if samples.is_empty() || samples.iter().any(|sample| !sample.is_finite()) {
        return Err("SOUND_FORMAT".into());
    }
    Ok(SamplesBuffer::new(channels, rate, samples))
}

fn clip_source(
    cache: &HashMap<&str, SamplesBuffer>,
    folder: &Path,
    id: &str,
) -> Result<SamplesBuffer, String> {
    if let Some(source) = cache.get(id) {
        return Ok(source.clone());
    }
    let user = user_id(id).ok_or("SOUND_MISSING")?;
    decode(&bounded_read(&folder.join(user.to_string()))?)
}

struct Ring {
    call_id: String,
    clip: String,
    player: Option<Player>,
    next: Instant,
}

struct Playback {
    sink: Option<MixerDeviceSink>,
    device: Option<String>,
    ring: Option<Ring>,
    effects: Vec<Player>,
    preview: Option<Player>,
    last_play: Instant,
}

impl Playback {
    fn start(&mut self, clip: SamplesBuffer, gain: f32) -> Result<Player, String> {
        if self.sink.is_none() {
            let selected = self
                .device
                .as_deref()
                .and_then(|id| audio::find_device(id).ok())
                .and_then(|device| DeviceSinkBuilder::from_device(device).ok())
                .and_then(|builder| {
                    builder
                        .with_buffer_size(cpal::BufferSize::Default)
                        .open_sink_or_fallback()
                        .ok()
                });
            let mut sink = selected
                .or_else(|| DeviceSinkBuilder::open_default_sink().ok())
                .ok_or("SOUND_NO_OUTPUT")?;
            sink.log_on_drop(false);
            self.sink = Some(sink);
        }
        let player = Player::connect_new(self.sink.as_ref().ok_or("SOUND_NO_OUTPUT")?.mixer());
        player.set_volume(gain);
        player.append(clip);
        self.last_play = Instant::now();
        Ok(player)
    }

    fn update_ring(
        &mut self,
        prefs: &Preferences,
        output: &Output,
        cache: &HashMap<&str, SamplesBuffer>,
        folder: &Path,
    ) {
        if self.device != output.device {
            self.effects.clear();
            self.preview = None;
            self.ring = None;
            self.sink = None;
            self.device = output.device.clone();
        }
        self.effects.retain(|voice| !voice.empty());
        if !prefs.enabled {
            self.effects.clear();
        }
        for voice in &self.effects {
            voice.set_volume(prefs.volume as f32 / 100.0);
        }
        if self.preview.as_ref().is_some_and(Player::empty) {
            self.preview = None;
        }
        let clip = prefs.clip(Event::Incoming);
        if let Some(id) = output
            .ringing
            .as_ref()
            .filter(|_| prefs.enabled && output.ring_volume > 0.0 && !clip.is_empty())
        {
            let mut ring = self
                .ring
                .take()
                .filter(|current| current.call_id == *id && current.clip == clip)
                .unwrap_or_else(|| Ring {
                    call_id: id.clone(),
                    clip: clip.to_owned(),
                    player: None,
                    next: Instant::now(),
                });
            if let Some(player) = &ring.player {
                player.set_volume(output.ring_volume);
            }
            if Instant::now() >= ring.next && ring.player.as_ref().is_none_or(Player::empty) {
                ring.next = Instant::now() + RING_PERIOD;
                ring.player = clip_source(cache, folder, clip)
                    .ok()
                    .and_then(|source| self.start(source, output.ring_volume).ok());
            }
            self.ring = Some(ring);
        } else {
            self.ring = None;
        }
        if self.ring.is_some() || !self.effects.is_empty() || self.preview.is_some() {
            self.last_play = Instant::now();
        } else if self.last_play.elapsed() >= Duration::from_millis(650) {
            self.sink = None;
        }
    }
}

fn playback(
    receiver: mpsc::Receiver<Request>,
    prefs: Arc<Mutex<Preferences>>,
    output: Arc<Mutex<Output>>,
    folder: PathBuf,
) {
    let cache: HashMap<_, _> = BUILT_INS
        .iter()
        .filter_map(|clip| decode(clip.bytes).ok().map(|source| (clip.id, source)))
        .collect();
    let mut player = Playback {
        sink: None,
        device: None,
        ring: None,
        effects: Vec::new(),
        preview: None,
        last_play: Instant::now(),
    };
    loop {
        let work = if player.sink.is_some() || player.ring.is_some() {
            receiver.recv_timeout(Duration::from_millis(80))
        } else {
            receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        let settings = prefs.lock().expect("sound settings").clone();
        let output = output.lock().expect("sound output").clone();
        player.update_ring(&settings, &output, &cache, &folder);
        match work {
            Ok(Request::Play(event))
                if settings.enabled && settings.volume > 0 && event != Event::Incoming =>
            {
                let id = settings.clip(event);
                if let Ok(source) = clip_source(&cache, &folder, id) {
                    if player.effects.len() >= MAX_EFFECTS {
                        player.effects.remove(0);
                    }
                    if let Ok(voice) = player.start(source, settings.volume as f32 / 100.0) {
                        player.effects.push(voice);
                    }
                }
            }
            Ok(Request::Preview(event, id, result)) => {
                player.preview = None;
                let gain = if event == Event::Incoming {
                    output.ring_volume
                } else {
                    settings.volume as f32 / 100.0
                };
                let played =
                    clip_source(&cache, &folder, &id).and_then(|source| player.start(source, gain));
                let _ = result.try_send(played.map(|voice| {
                    player.preview = Some(voice);
                }));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            _ => {}
        }
    }
}

#[tauri::command]
pub fn voks_sounds(engine: State<'_, Arc<SoundEngine>>) -> SoundView {
    engine.view()
}

#[tauri::command]
pub fn voks_sound_licenses() -> [(&'static str, &'static str); 3] {
    [
        (
            "Kenney Interface Sounds",
            include_str!("../../sounds/kenney-interface/LICENSE.txt"),
        ),
        (
            "Kenney UI Audio",
            include_str!("../../sounds/kenney-ui/LICENSE.txt"),
        ),
        (
            "KDE Ocean",
            include_str!("../../sounds/kde-ocean/CC-BY-SA-4.0.txt"),
        ),
    ]
}

#[tauri::command]
pub async fn voks_sound_update(
    engine: State<'_, Arc<SoundEngine>>,
    change: SoundEdit,
) -> Result<SoundView, String> {
    let engine = Arc::clone(engine.inner());
    crate::blocking(move || engine.update(change)).await
}

#[tauri::command]
pub fn voks_sound_event(engine: State<'_, Arc<SoundEngine>>, event: Event) {
    engine.play(event);
}

#[tauri::command]
pub async fn voks_sound_preview(
    engine: State<'_, Arc<SoundEngine>>,
    event: Event,
    clip: String,
) -> Result<(), String> {
    let engine = Arc::clone(engine.inner());
    crate::blocking(move || engine.preview(event, clip)).await
}

#[tauri::command]
pub async fn voks_sound_import(
    app: tauri::AppHandle,
) -> Result<Option<(SoundView, String)>, String> {
    let engine = Arc::clone(app.state::<Arc<SoundEngine>>().inner());
    crate::blocking(move || {
        rfd::FileDialog::new()
            .add_filter("Аудиофайлы", &["wav", "ogg", "oga", "mp3"])
            .pick_file()
            .map(|path| engine.import(&path))
            .transpose()
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_clips_decode_and_supply_every_default() {
        let prefs = Preferences::default();
        for clip in BUILT_INS {
            assert!(clip.bytes.starts_with(b"OggS"), "{}", clip.id);
            let source = decode(clip.bytes).unwrap_or_else(|error| panic!("{}: {error}", clip.id));
            assert!(
                source.total_duration().is_some_and(|time| !time.is_zero()),
                "{}",
                clip.id
            );
        }
        for event in EVENTS {
            assert!(
                BUILT_INS.iter().any(|clip| clip.id == prefs.clip(event.id)),
                "{}",
                event.label
            );
        }
    }

    #[test]
    fn custom_assignment_roundtrips_and_silence_is_explicit() {
        let mut prefs = Preferences::default();
        prefs.assignments.insert(Event::Incoming, String::new());
        prefs
            .assignments
            .insert(Event::Button, "kenney-ui/click1".into());
        let prefs: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(prefs.clip(Event::Incoming), "");
        assert_eq!(prefs.clip(Event::Button), "kenney-ui/click1");
    }

    #[test]
    fn file_import_keeps_original_bytes_and_reset_keeps_the_file() {
        let directory = std::env::temp_dir().join(format!("voks-sounds-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let input = directory.join("author.ogg");
        fs::write(&input, BUILT_INS[0].bytes).unwrap();
        let engine = SoundEngine::open(directory.clone());
        let (_, imported) = engine.import(&input).unwrap();
        let stored = directory
            .join("sounds")
            .join(user_id(&imported).unwrap().to_string());
        assert_eq!(fs::read(&stored).unwrap(), BUILT_INS[0].bytes);
        let edit = SoundEdit {
            enabled: Some(false),
            volume: Some(44),
            event: Some(Event::Incoming),
            clip: Some(imported.clone()),
            reset_assignments: false,
        };
        engine.update(edit).unwrap();
        let reopened = SoundEngine::open(directory.clone());
        let view = reopened.view();
        assert!(!view.enabled);
        assert_eq!(view.volume, 44);
        assert_eq!(view.assignments[&Event::Incoming], imported);
        reopened
            .update(SoundEdit {
                enabled: None,
                volume: None,
                event: None,
                clip: None,
                reset_assignments: true,
            })
            .unwrap();
        assert_eq!(
            reopened.view().assignments[&Event::Incoming],
            "kde-ocean/phone-incoming-call"
        );
        assert!(stored.is_file());
        drop(engine);
        drop(reopened);
        for file in [input, stored, directory.join("sounds-v1.json")] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(directory.join("sounds")).unwrap();
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn the_native_mixer_outputs_audio_from_the_authored_ringtone() {
        let file = BUILT_INS
            .iter()
            .find(|clip| clip.id == "kde-ocean/phone-incoming-call")
            .unwrap();
        let (mixer, samples) =
            rodio::mixer::mixer(2.try_into().unwrap(), 48_000.try_into().unwrap());
        let player = Player::connect_new(&mixer);
        player.append(decode(file.bytes).unwrap());
        let peak = samples.take(48_000).map(f32::abs).fold(0.0, f32::max);
        assert!(peak > 0.02);
    }
}
