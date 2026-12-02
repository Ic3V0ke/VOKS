use crate::bridge::BridgeManager;
use crate::profile::{self, FileState, Library, RecordingEntry};
use crate::record_codec::Codec;
use arc_swap::ArcSwapOption;
use chrono::Local;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, MoveFileExW, MOVEFILE_WRITE_THROUGH};

const LIVE: u8 = 0;
const USER_STOP: u8 = 1;
const CALL_END: u8 = 2;
const ROUTE_CHANGE: u8 = 3;
const LINK_LOST: u8 = 4;
const OVERLOADED: u8 = 5;
const APP_EXIT: u8 = 6;
const FRAME_BYTES: usize = 1920;
const SLOTS: u64 = 14;
pub const CHANGED: &str = "voks-recording";

#[derive(Clone, Copy)]
pub enum Side {
    Tx,
    Rx,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeEnd {
    CallEnded = CALL_END,
    RouteChanged = ROUTE_CHANGE,
    LinkLost = LINK_LOST,
}

impl BridgeEnd {
    pub fn from_wire(result: Result<&str, &str>) -> Self {
        match result {
            Ok("CALL_ENDED") => Self::CallEnded,
            Ok(_) => Self::RouteChanged,
            Err(_) => Self::LinkLost,
        }
    }
}

struct Frame {
    side: Side,
    sequence: u32,
    at: u64,
    samples: [u8; FRAME_BYTES],
}

struct Feed {
    writer: SyncSender<Frame>,
    started: Instant,
    reason: AtomicU8,
}

impl Feed {
    fn finish(&self, reason: u8) {
        let _ = self
            .reason
            .compare_exchange(LIVE, reason, Ordering::AcqRel, Ordering::Relaxed);
    }

    fn reason(&self) -> u8 {
        self.reason.load(Ordering::Acquire)
    }
}

pub struct Tap {
    status: AtomicU8,
    sink: ArcSwapOption<Feed>,
}

impl Default for Tap {
    fn default() -> Self {
        Self {
            status: AtomicU8::new(LINK_LOST),
            sink: ArcSwapOption::empty(),
        }
    }
}

impl Tap {
    pub fn activate(&self) {
        self.status.store(LIVE, Ordering::Release);
    }

    pub fn end(&self, reason: BridgeEnd) {
        let _ = self.status.compare_exchange(
            LIVE,
            reason as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        if let Some(feed) = self.sink.swap(None) {
            feed.finish(self.status.load(Ordering::Acquire));
        }
    }

    fn attach(&self, feed: Arc<Feed>) {
        self.sink.store(Some(feed.clone()));
        let status = self.status.load(Ordering::Acquire);
        if status != LIVE {
            feed.finish(status);
        }
    }

    pub fn push(&self, side: Side, sequence: u32, pcm: &[u8], muted: bool) {
        let sink = self.sink.load();
        let Some(feed) = sink.as_ref() else { return };
        if feed.reason() != LIVE || pcm.len() > FRAME_BYTES {
            return;
        }
        let mut frame = Frame {
            side,
            sequence,
            at: feed.started.elapsed().as_millis() as u64 / 20,
            samples: [0; FRAME_BYTES],
        };
        if !muted {
            frame.samples[..pcm.len()].copy_from_slice(pcm);
        }
        if matches!(feed.writer.try_send(frame), Err(TrySendError::Full(_))) {
            feed.finish(OVERLOADED);
        }
    }
}

#[derive(Clone)]
pub struct Input {
    pub call_id: String,
    pub rate: u32,
    pub tap: Arc<Tap>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingView {
    call_id: Option<String>,
    phase: &'static str,
    started_at: Option<u64>,
    error: Option<String>,
}

struct Active {
    entry: RecordingEntry,
    feed: Arc<Feed>,
    tap: Arc<Tap>,
}

#[derive(Default)]
struct Controller {
    active: Option<Active>,
    attempted: Option<String>,
    resume: Option<String>,
    pending: Option<Input>,
    error: Option<(String, String)>,
}

pub struct Recorder {
    app: AppHandle,
    library: Arc<Library>,
    state: Mutex<Controller>,
    complete: Condvar,
}

impl Recorder {
    pub fn new(app: AppHandle, library: Arc<Library>) -> Self {
        Self {
            app,
            library,
            state: Mutex::new(Controller::default()),
            complete: Condvar::new(),
        }
    }

    pub fn recover(&self) {
        if !self
            .library
            .snapshot()
            .recordings
            .iter()
            .any(|entry| entry.state == FileState::Writing)
        {
            return;
        }
        let _ = self.library.update(|profile| {
            for entry in profile
                .recordings
                .iter_mut()
                .filter(|entry| entry.state == FileState::Writing)
            {
                if entry.file.is_file() {
                    entry.state = FileState::Partial;
                    entry.issue = Some("RECORD_INTERRUPTED".into());
                } else {
                    entry.state = FileState::Failed;
                    entry.issue = Some(if temporary(entry).is_file() {
                        "RECORD_PARTIAL_RETAINED".into()
                    } else {
                        "RECORD_FILE_MISSING".into()
                    });
                }
            }
            Ok(())
        });
    }

    pub fn view(&self) -> RecordingView {
        let state = self.state.lock().unwrap();
        if let Some(active) = &state.active {
            RecordingView {
                call_id: Some(active.entry.call_id.clone()),
                phase: if active.feed.reason() == LIVE {
                    "recording"
                } else {
                    "stopping"
                },
                started_at: Some(active.entry.started_at),
                error: None,
            }
        } else if let Some((call_id, error)) = &state.error {
            RecordingView {
                call_id: Some(call_id.clone()),
                phase: "error",
                started_at: None,
                error: Some(error.clone()),
            }
        } else {
            RecordingView {
                call_id: None,
                phase: "idle",
                started_at: None,
                error: None,
            }
        }
    }

    pub fn recording_call(&self) -> Option<String> {
        self.state.lock().ok()?.active.as_ref().map(|active| active.entry.call_id.clone())
    }

    fn notify(&self) {
        let view = self.view();
        if let Some(sounds) = self.app.try_state::<Arc<crate::sounds::SoundEngine>>() {
            sounds.recording(matches!(view.phase, "recording" | "stopping"));
        }
        crate::desktop_runtime::tray_recording(&self.app, view.phase == "recording");
        let _ = self.app.emit(CHANGED, view);
    }

    pub fn offer(self: &Arc<Self>, input: Input) {
        let recorder = Arc::clone(self);
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = recorder.start(input.clone(), false) {
                recorder.state.lock().unwrap().error = Some((input.call_id, error));
                recorder.notify();
            }
        });
    }

    fn start(self: &Arc<Self>, input: Input, manual: bool) -> Result<(), String> {
        if input.tap.status.load(Ordering::Acquire) != LIVE {
            return if manual {
                Err("RECORD_BRIDGE_REQUIRED".into())
            } else {
                Ok(())
            };
        }
        let profile = self.library.snapshot();
        let mut state = self.state.lock().map_err(|_| "RECORD_START_FAILED")?;
        if state.active.is_some() {
            return if manual {
                Err("RECORD_BUSY".into())
            } else {
                state.pending = Some(input);
                Ok(())
            };
        }
        let same_call = state.attempted.as_deref() == Some(&input.call_id);
        let resume =
            state.resume.as_deref() == Some(&input.call_id) && profile.prefs.resume_recording;
        if !manual && !(resume || (!same_call && profile.prefs.auto_record)) {
            return Ok(());
        }
        state.attempted = Some(input.call_id.clone());
        state.resume = None;
        state.error = None;
        let directory = profile.recording_folder.ok_or("RECORD_FOLDER_REQUIRED")?;
        if !profile::user_folder(&self.library, &directory) {
            return Err("RECORD_FOLDER_UNAVAILABLE".into());
        }
        let caller = profile.history.iter().find(|call| call.id == input.call_id);
        let id = Uuid::new_v4();
        let mut stem = format!("VOKS-{}", Local::now().format("%Y-%m-%d_%H-%M-%S"));
        if profile.prefs.name_recordings {
            if let Some(hint) =
                caller.and_then(|call| call.name.as_deref().or(call.number.as_deref()))
            {
                let hint = safe_hint(hint);
                if !hint.is_empty() {
                    stem.push('-');
                    stem.push_str(&hint);
                }
            }
        }
        let entry = RecordingEntry {
            id,
            call_id: input.call_id.clone(),
            file: directory.join(format!(
                "{stem}-{id}.{}",
                profile.prefs.recording_format.extension()
            )),
            format: profile.prefs.recording_format,
            started_at: now(),
            duration_ms: 0,
            state: FileState::Writing,
            issue: None,
        };
        let part = temporary(&entry);
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(|_| "RECORD_FOLDER_UNAVAILABLE")?;
        let codec = match Codec::new(file, entry.format, input.rate) {
            Ok(codec) => codec,
            Err(error) => {
                let _ = fs::remove_file(&part);
                return Err(error);
            }
        };
        if let Err(error) = self.library.update(|p| {
            p.recordings.push(entry.clone());
            Ok(())
        }) {
            drop(codec);
            let _ = fs::remove_file(part);
            return Err(error);
        }
        let (writer, queue) = mpsc::sync_channel(160);
        let feed = Arc::new(Feed {
            writer,
            started: Instant::now(),
            reason: AtomicU8::new(LIVE),
        });
        state.active = Some(Active {
            entry: entry.clone(),
            feed: feed.clone(),
            tap: input.tap.clone(),
        });
        input.tap.attach(feed.clone());
        let recorder = Arc::clone(self);
        let worker_feed = feed.clone();
        let worker_entry = entry.clone();
        let spawned = thread::Builder::new()
            .name("voks-recording".into())
            .spawn(move || {
                recorder.write(worker_entry, worker_feed, queue, codec, input.rate);
            });
        if spawned.is_err() {
            feed.finish(APP_EXIT);
            if let Some(active) = state.active.take() {
                active.tap.sink.store(None);
            }
            let _ = self.library.update(|profile| {
                if let Some(saved) = profile.recordings.iter_mut().find(|saved| saved.id == id) {
                    saved.state = FileState::Failed;
                    saved.issue = Some("RECORD_START_FAILED".into());
                }
                Ok(())
            });
            let _ = fs::remove_file(part);
            return Err("RECORD_START_FAILED".into());
        }
        drop(state);
        profile::notify(&self.app);
        self.notify();
        Ok(())
    }

    fn write(
        self: &Arc<Self>,
        entry: RecordingEntry,
        feed: Arc<Feed>,
        queue: Receiver<Frame>,
        mut codec: Codec,
        rate: u32,
    ) {
        let result = collect(&feed, queue, &mut codec, (rate / 25) as usize);
        let duration = codec.duration();
        let reason = feed.reason();
        let part = temporary(&entry);
        let finalized = codec.finish().and_then(|_| {
            if duration > 0 {
                move_new(&part, &entry.file).map_err(|_| "RECORD_WRITE_FAILED".into())
            } else {
                let _ = fs::remove_file(part);
                Err("RECORD_NO_AUDIO".into())
            }
        });
        let linked_issue = match reason {
            LINK_LOST => Some("RECORD_LINK_LOST"),
            ROUTE_CHANGE => Some("RECORD_ROUTE_CHANGED"),
            OVERLOADED => Some("RECORD_QUEUE_FULL"),
            _ => None,
        };
        let gaps = matches!(result, Ok(true));
        let issue = result
            .err()
            .or_else(|| finalized.as_ref().err().cloned())
            .or_else(|| linked_issue.map(str::to_owned))
            .or_else(|| gaps.then(|| "RECORD_PCM_GAPS".into()));
        let saved = self.library.update(|profile| {
            let saved = profile
                .recordings
                .iter_mut()
                .find(|saved| saved.id == entry.id)
                .ok_or("RECORD_FILE_MISSING")?;
            saved.duration_ms = duration;
            saved.state = match (&finalized, &issue) {
                (Ok(()), None) => FileState::Ready,
                (Ok(()), Some(_)) => FileState::Partial,
                (Err(_), _) => FileState::Failed,
            };
            saved.issue = issue.clone();
            Ok(())
        });
        let pending = {
            let mut state = self.state.lock().unwrap();
            if let Some(active) = state.active.take() {
                active.tap.sink.store(None);
            }
            state.error = saved
                .err()
                .or(issue)
                .map(|error| (entry.call_id.clone(), error));
            state.resume = (reason == LINK_LOST).then_some(entry.call_id);
            self.complete.notify_all();
            state.pending.take()
        };
        profile::notify(&self.app);
        self.notify();
        if let Some(input) = pending {
            self.offer(input);
        }
    }

    fn stop(&self, call_id: Option<&str>, reason: u8) {
        if let Ok(mut state) = self.state.lock() {
            if state
                .active
                .as_ref()
                .is_some_and(|active| call_id.is_none_or(|call| call == active.entry.call_id))
            {
                state.active.as_ref().unwrap().feed.finish(reason);
                state.pending = None;
                state.resume = None;
            }
        }
        self.notify();
    }

    pub fn shutdown(&self) {
        self.stop(None, APP_EXIT);
        if let Ok(state) = self.state.lock() {
            let _ = self
                .complete
                .wait_timeout_while(state, Duration::from_secs(3), |s| s.active.is_some());
        }
    }
}

#[derive(Default)]
struct Voices {
    left: Option<[u8; FRAME_BYTES]>,
    right: Option<[u8; FRAME_BYTES]>,
}

struct Alignment([Option<(u32, u64)>; 2]);

impl Alignment {
    fn slot(&mut self, frame: &Frame) -> u64 {
        let origin = &mut self.0[match frame.side {
            Side::Tx => 0,
            Side::Rx => 1,
        }];
        let (start, at) = *origin.get_or_insert((frame.sequence, frame.at));
        let estimate = at + u64::from(frame.sequence.wrapping_sub(start));
        if estimate.abs_diff(frame.at) > SLOTS {
            *origin = Some((frame.sequence, frame.at));
            frame.at
        } else {
            estimate
        }
    }
}

fn collect(
    feed: &Feed,
    queue: Receiver<Frame>,
    codec: &mut Codec,
    bytes: usize,
) -> Result<bool, String> {
    let mut alignment = Alignment([None, None]);
    let mut waiting = BTreeMap::<u64, Voices>::new();
    let mut next = 0;
    let mut first_slot = [None, None];
    let mut last_slot = [0, 0];
    let mut gaps = false;
    let mut interleave = vec![0; bytes * 2];
    loop {
        let ending = feed.reason() != LIVE;
        let first = if ending {
            queue.try_recv().ok()
        } else {
            queue.recv_timeout(Duration::from_millis(45)).ok()
        };
        for frame in first.into_iter().chain(queue.try_iter().take(160)) {
            let slot = alignment.slot(&frame);
            if slot < next {
                gaps = true;
                continue;
            }
            if slot - next > 1000 {
                feed.finish(LINK_LOST);
                return Err("RECORD_LINK_LOST".into());
            }
            let lane = if matches!(frame.side, Side::Tx) { 0 } else { 1 };
            first_slot[lane].get_or_insert(slot);
            last_slot[lane] = last_slot[lane].max(slot);
            let voices = waiting.entry(slot).or_default();
            match frame.side {
                Side::Tx => voices.left = Some(frame.samples),
                Side::Rx => voices.right = Some(frame.samples),
            }
        }
        let clock = feed.started.elapsed().as_millis() as u64 / 20;
        let queued = waiting.last_key_value().map_or(next, |(slot, _)| slot + 1);
        let through = if ending {
            queued
        } else {
            queued.min(clock.saturating_sub(SLOTS))
        };
        while next < through {
            let voices = waiting.remove(&next).unwrap_or_default();
            gaps |= [voices.left.is_none(), voices.right.is_none()]
                .into_iter()
                .enumerate()
                .any(|(lane, empty)| {
                    empty
                        && first_slot[lane].is_some_and(|first| first <= next)
                        && next < last_slot[lane]
                });
            fill_block(&voices, bytes, &mut interleave);
            if let Err(error) = codec.write_block(&interleave) {
                feed.finish(OVERLOADED);
                return Err(error);
            }
            next += 1;
        }
        if ending {
            // A whole missing direction, or a gap at either end larger than the
            // reorder window, is incomplete even when the other lane is clean.
            gaps |= match (first_slot[0], first_slot[1]) {
                (Some(left), Some(right)) => left.abs_diff(right) > SLOTS
                    || last_slot[0].abs_diff(last_slot[1]) > SLOTS,
                (None, None) => false,
                _ => true,
            };
            return Ok(gaps);
        }
    }
}

fn fill_block(voices: &Voices, bytes: usize, output: &mut [u8]) {
    for (sample, stereo) in (0..bytes).step_by(2).zip(output.chunks_exact_mut(4)) {
        stereo[..2].copy_from_slice(
            voices
                .left
                .as_ref()
                .map_or(&[0, 0], |left| &left[sample..sample + 2]),
        );
        stereo[2..].copy_from_slice(
            voices
                .right
                .as_ref()
                .map_or(&[0, 0], |right| &right[sample..sample + 2]),
        );
    }
}

fn temporary(entry: &RecordingEntry) -> PathBuf {
    entry
        .file
        .with_extension(format!("{}.partial", entry.format.extension()))
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let moved = unsafe {
        MoveFileExW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn safe_hint(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '+'))
        .take(45)
        .collect::<String>()
        .trim()
        .replace(' ', "-")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn prepare_folder(path: PathBuf) -> Result<PathBuf, String> {
    let path = path
        .canonicalize()
        .map_err(|_| "RECORD_FOLDER_UNAVAILABLE")?;
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Err("RECORD_FOLDER_LOCAL_ONLY".into()),
        },
        _ => return Err("RECORD_FOLDER_LOCAL_ONLY".into()),
    };
    let root = PathBuf::from(format!("{}:\\", drive as char));
    if !matches!(unsafe { GetDriveTypeW(wide(&root).as_ptr()) }, 2 | 3 | 6) {
        return Err("RECORD_FOLDER_LOCAL_ONLY".into());
    }
    let probe = path.join(format!(".voks-{}.tmp", Uuid::new_v4()));
    File::options()
        .create_new(true)
        .write(true)
        .open(&probe)
        .map_err(|_| "RECORD_FOLDER_UNAVAILABLE")?;
    fs::remove_file(probe).map_err(|_| "RECORD_FOLDER_UNAVAILABLE")?;
    Ok(path)
}

#[tauri::command]
pub fn voks_recording(recorder: State<'_, Arc<Recorder>>) -> RecordingView {
    recorder.view()
}

#[tauri::command]
pub async fn voks_record_start(app: AppHandle, call_id: String) -> Result<(), String> {
    if !app
        .state::<crate::phone::PhoneController>()
        .recordable(&call_id)
    {
        return Err("RECORD_BRIDGE_REQUIRED".into());
    }
    let input = app
        .state::<BridgeManager>()
        .recording_input(&call_id)
        .ok_or("RECORD_BRIDGE_REQUIRED")?;
    let recorder = Arc::clone(app.state::<Arc<Recorder>>().inner());
    crate::blocking(move || recorder.start(input, true)).await
}

#[tauri::command]
pub fn voks_record_stop(recorder: State<'_, Arc<Recorder>>, call_id: String) {
    recorder.stop(Some(&call_id), USER_STOP);
}

#[tauri::command]
pub async fn voks_record_pick_folder(app: AppHandle) -> Result<bool, String> {
    let path = crate::blocking(|| {
        Ok(rfd::FileDialog::new()
            .set_title("Папка для записей VOKS")
            .pick_folder())
    })
    .await?;
    let Some(path) = path else { return Ok(false) };
    profile::change(app, move |library| {
        let path = prepare_folder(path)?;
        library.update(|profile| {
            profile.recording_folder = Some(path);
            Ok(true)
        })
    })
    .await
}

#[tauri::command]
pub async fn voks_record_open(
    app: AppHandle,
    id: Option<Uuid>,
    folder: bool,
) -> Result<(), String> {
    let library = Arc::clone(app.state::<Arc<Library>>().inner());
    crate::blocking(move || {
        let path = if let Some(id) = id {
            if folder {
                library
                    .recording(id)
                    .and_then(|record| record.file.parent().map(Path::to_path_buf))
            } else {
                library.recording_path(id)
            }
        } else if folder {
            library.snapshot().recording_folder
        } else {
            None
        };
        let path = path
            .filter(|path| path.exists())
            .ok_or("RECORD_FILE_MISSING")?;
        let verb = wide(Path::new("open"));
        let value = wide(&path);
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                value.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if result as isize > 32 {
            Ok(())
        } else {
            Err("RECORD_OPEN_FAILED".into())
        }
    })
    .await
}

#[tauri::command]
pub async fn voks_record_remove(app: AppHandle, id: Uuid) -> Result<(), String> {
    profile::change(app, move |library| {
        let entry = library.recording(id).ok_or("RECORD_FILE_MISSING")?;
        if entry.state == FileState::Writing {
            return Err("RECORD_BUSY".into());
        }
        for file in [temporary(&entry), entry.file] {
            match fs::remove_file(file) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err("RECORD_DELETE_FAILED".into()),
            }
        }
        library.update(|profile| {
            profile.recordings.retain(|entry| entry.id != id);
            Ok(())
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::RecordingFormat;
    use std::process::Command;

    fn signal(value: i16) -> [u8; FRAME_BYTES] {
        let mut bytes = [0; FRAME_BYTES];
        for sample in bytes.chunks_exact_mut(2) {
            sample.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn feed(bound: usize) -> (Arc<Feed>, Receiver<Frame>) {
        let (writer, queue) = mpsc::sync_channel(bound);
        (
            Arc::new(Feed {
                writer,
                started: Instant::now(),
                reason: AtomicU8::new(LIVE),
            }),
            queue,
        )
    }

    #[test]
    fn mute_is_recorded_as_silence_and_a_full_queue_stops_recording() {
        let tap = Tap::default();
        let (feed, queue) = feed(1);
        tap.activate();
        tap.sink.store(Some(feed.clone()));
        tap.push(Side::Tx, 0, &signal(42), true);
        assert!(queue
            .try_recv()
            .unwrap()
            .samples
            .iter()
            .all(|sample| *sample == 0));
        tap.push(Side::Rx, 0, &signal(-33), false);
        tap.push(Side::Tx, 1, &signal(84), false);
        assert_eq!(feed.reason(), OVERLOADED);
        assert_eq!(
            &queue.try_recv().unwrap().samples[..2],
            &(-33_i16).to_le_bytes()
        );
        tap.end(BridgeEnd::LinkLost);
        assert!(tap.sink.load().is_none());
    }

    #[test]
    fn explicit_bridge_end_survives_the_stop_ack_and_late_record_start() {
        for reason in [BridgeEnd::CallEnded, BridgeEnd::LinkLost] {
            let tap = Tap::default();
            let (active, _) = feed(1);
            tap.activate();
            tap.attach(active.clone());
            tap.end(reason);
            tap.end(BridgeEnd::from_wire(Ok("STOPPED")));
            assert_eq!(active.reason(), reason as u8);

            let (late, _) = feed(1);
            tap.attach(late.clone());
            assert_eq!(late.reason(), reason as u8);
        }
    }

    #[test]
    fn sequence_alignment_does_not_accumulate_arrival_jitter_over_twenty_minutes() {
        let mut alignment = Alignment([None, None]);
        let mut frame = Frame { side: Side::Tx, sequence: 0, at: 0, samples: [0; FRAME_BYTES] };
        for slot in 0..60_000_u64 {
            frame.side = Side::Tx;
            frame.sequence = (u32::MAX - 200).wrapping_add(slot as u32);
            frame.at = slot;
            assert_eq!(alignment.slot(&frame), slot);
            frame.side = Side::Rx;
            frame.sequence = 300 + slot as u32;
            frame.at = slot + 2 + slot % 5;
            assert_eq!(alignment.slot(&frame), slot + 2);
        }
    }

    #[test]
    fn file_with_a_missing_direction_is_incomplete() {
        let path = std::env::temp_dir().join(format!("voks-one-lane-{}.wav", Uuid::new_v4()));
        let file = File::options().create_new(true).write(true).open(&path).unwrap();
        let mut codec = Codec::new(file, RecordingFormat::Wav, 48_000).unwrap();
        let (feed, queue) = feed(2);
        feed.writer.try_send(Frame { side: Side::Tx, sequence: 0, at: 0, samples: signal(1_234) }).unwrap();
        feed.finish(CALL_END);
        assert!(collect(&feed, queue, &mut codec, FRAME_BYTES).unwrap());
        codec.finish().unwrap();
        fs::remove_file(path).unwrap();
    }

    fn fixture(format: RecordingFormat) -> (PathBuf, Vec<u8>) {
        let path = std::env::temp_dir().join(format!(
            "voks-codec-{}.{}",
            Uuid::new_v4(),
            format.extension()
        ));
        let file = File::options()
            .create_new(true)
            .write(true)
            .open(&path)
            .unwrap();
        let mut codec = Codec::new(file, format, 48_000).unwrap();
        let (feed, queue) = feed(5);
        for (side, sequence, at, samples) in [
            (Side::Tx, 0, 0, signal(1_234)),
            (Side::Rx, 11, 0, signal(-2_345)),
            (Side::Rx, 13, 2, signal(-3_456)),
        ] {
            feed.writer
                .try_send(Frame {
                    side,
                    sequence,
                    at,
                    samples,
                })
                .unwrap();
        }
        feed.finish(CALL_END);
        assert!(collect(&feed, queue, &mut codec, FRAME_BYTES).unwrap());
        assert_eq!(codec.duration(), 60);
        codec.finish().unwrap();
        let mut expected = Vec::new();
        for (left, right) in [(1_234_i16, -2_345_i16), (0, 0), (0, -3_456)] {
            for _ in 0..960 {
                expected.extend_from_slice(&left.to_le_bytes());
                expected.extend_from_slice(&right.to_le_bytes());
            }
        }
        (path, expected)
    }

    #[test]
    fn wav_is_finalized_with_independent_channels_and_silence_in_gaps() {
        let (path, expected) = fixture(RecordingFormat::Wav);
        let content = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(&content[0..4], b"RIFF");
        assert_eq!(&content[22..24], &2u16.to_le_bytes());
        assert_eq!(&content[24..28], &48_000u32.to_le_bytes());
        assert_eq!(&content[40..44], &(expected.len() as u32).to_le_bytes());
        assert_eq!(&content[44..], &expected);
    }

    #[test]
    #[ignore = "requires FFmpeg as an independent local FLAC decoder"]
    fn flac_decodes_to_the_same_interleaved_samples() {
        let (path, expected) = fixture(RecordingFormat::Flac);
        let decoded = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&path)
            .args(["-f", "s16le", "pipe:1"])
            .output();
        let _ = fs::remove_file(path);
        let decoded = decoded.expect("FFmpeg installed");
        assert!(decoded.status.success(), "independent FLAC decoder failed");
        assert_eq!(decoded.stdout, expected);
    }

    #[test]
    fn writing_to_a_read_only_handle_fails_before_capture_and_no_file_is_replaced() {
        let (destination, _) = fixture(RecordingFormat::Wav);
        let (temporary, _) = fixture(RecordingFormat::Wav);
        let existing = File::open(&destination).unwrap();
        assert!(Codec::new(existing, RecordingFormat::Wav, 48_000).is_err());
        assert!(move_new(&temporary, &destination).is_err());
        assert!(destination.exists() && temporary.exists());
        let _ = fs::remove_file(destination);
        let _ = fs::remove_file(temporary);
    }
}
