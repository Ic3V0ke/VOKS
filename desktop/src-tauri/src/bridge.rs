use crate::bridge_adb::Forward;
use crate::bridge_audio::{pcm16, AudioBuffer, AudioControls, Duplex, Levels, LinearResampler};
use crate::bridge_wire::{self as wire, RelativeDelay};
use crate::lan_transport::{LanAudioTarget, LanSocket, WireSocket};
use crate::mic_processing;
use crate::pcm::SampleRate;
use crate::recording::{self, BridgeEnd, Side, Tap};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::f32::consts::TAU;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FRAME_TIME: Duration = Duration::from_millis(20);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeOptions {
    pub transport_id: Option<u32>,
    pub input_id: Option<String>,
    pub output_id: Option<String>,
    pub backend: u8,
    pub rate: u32,
    pub isolate: bool,
    pub call_id: Option<String>,
    pub initial_muted: Option<bool>,
    pub rx_gain: Option<f32>,
    pub tx_gain: Option<f32>,
    #[serde(skip)]
    pub(crate) processing: mic_processing::Settings,
    #[serde(skip)]
    pub(crate) lan: Option<LanAudioTarget>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PhoneStats {
    backend: u8,
    rate: u32,
    tx_track_rate: u32,
    rx_route: String,
    tx_route: String,
    isolation_mode: bool,
    call_state: String,
    phone_rx_frames: u64,
    phone_tx_frames: u64,
    phone_tx_played: u64,
    phone_rx_queue: u64,
    phone_tx_queue: u64,
    phone_underruns: u64,
    phone_track_underruns: u64,
    phone_overruns: u64,
    phone_lost: u64,
    phone_stale: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub(crate) phase: &'static str,
    pub(crate) message: Option<String>,
    pub(crate) muted: bool,
    transport: Option<&'static str>,
    backend: Option<u8>,
    rate: Option<u32>,
    input_rate: Option<u32>,
    output_rate: Option<u32>,
    phone: Option<PhoneStats>,
    tx: Levels,
    rx: Levels,
    highest_tx_peak: f32,
    highest_rx_peak: f32,
    tx_frames: u64,
    rx_frames: u64,
    tx_tone_frames: u64,
    tx_mic_frames: u64,
    tx_queue_ms: f32,
    rx_queue_ms: f32,
    tx_overrun_samples: u64,
    rx_overrun_samples: u64,
    rx_underruns: u64,
    tx_underruns: u64,
    rx_lost_frames: u64,
    rx_stale_frames: u64,
    skipped_tx_ticks: u64,
    rtt_ms: Option<f32>,
    max_rtt_ms: Option<f32>,
    estimated_rx_ms: Option<f32>,
    elapsed_ms: u64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            phase: "IDLE",
            message: None,
            muted: true,
            transport: None,
            backend: None,
            rate: None,
            input_rate: None,
            output_rate: None,
            phone: None,
            tx: Levels::default(),
            rx: Levels::default(),
            highest_tx_peak: 0.0,
            highest_rx_peak: 0.0,
            tx_frames: 0,
            rx_frames: 0,
            tx_tone_frames: 0,
            tx_mic_frames: 0,
            tx_queue_ms: 0.0,
            rx_queue_ms: 0.0,
            tx_overrun_samples: 0,
            rx_overrun_samples: 0,
            rx_underruns: 0,
            tx_underruns: 0,
            rx_lost_frames: 0,
            rx_stale_frames: 0,
            skipped_tx_ticks: 0,
            rtt_ms: None,
            max_rtt_ms: None,
            estimated_rx_ms: None,
            elapsed_ms: 0,
        }
    }
}

#[derive(Default)]
pub struct BridgeManager(Mutex<Option<Job>>);

struct Job {
    state: Arc<Session>,
    thread: JoinHandle<()>,
}

struct Session {
    snapshot: Mutex<Snapshot>,
    controls: Arc<AudioControls>,
    stop: AtomicBool,
    live: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
    clock: Instant,
    report: PathBuf,
    call_id: Option<String>,
    rate: u32,
    recording: Arc<Tap>,
}

impl Session {
    fn with_stats(&self, edit: impl FnOnce(&mut Snapshot)) {
        if let Ok(mut snapshot) = self.snapshot.lock() {
            edit(&mut snapshot);
        }
    }

    fn snapshot(&self) -> Snapshot {
        let mut stats = self
            .snapshot
            .lock()
            .map(|value| value.clone())
            .unwrap_or_default();
        stats.muted = self.controls.muted.load(Relaxed);
        stats
    }

    fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }
    fn micros(&self) -> u64 {
        self.clock.elapsed().as_micros() as u64
    }

    fn request_stop(&self) {
        self.stop.store(true, Relaxed);
        if !self.live.load(Relaxed) {
            if let Ok(socket) = self.socket.lock() {
                if let Some(socket) = socket.as_ref() {
                    let _ = socket.shutdown(Shutdown::Both);
                }
            }
        }
    }

    fn save(&self) {
        if let Some(directory) = self.report.parent() {
            let _ = std::fs::create_dir_all(directory);
        }
        let path = self.report.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_vec_pretty(&self.snapshot()) {
            if std::fs::write(&path, json).is_ok() {
                let _ = std::fs::rename(&path, &self.report);
            }
        }
    }
}

impl BridgeManager {
    pub fn start(&self, options: BridgeOptions, directory: &Path) -> Result<(), String> {
        let rate = SampleRate::try_from(options.rate)?;
        if !matches!(options.backend, 1 | 2) {
            return Err("Invalid Android audio backend".into());
        }
        let mut job = self.0.lock().map_err(|_| "Bridge lock failed")?;
        if job.as_ref().is_some_and(|job| !job.thread.is_finished()) {
            return Err("Stop the current bridge first.".into());
        }
        let controls = Arc::new(AudioControls::default());
        controls.gains(
            options.rx_gain.unwrap_or(1.0),
            options.tx_gain.unwrap_or(1.0),
        )?;
        controls.set_processing(options.processing);
        controls
            .muted
            .store(options.initial_muted.unwrap_or(true), Relaxed);
        let state = Arc::new(Session {
            snapshot: Mutex::new(Snapshot {
                phase: "CONNECTING",
                backend: Some(options.backend),
                transport: Some(if options.lan.is_some() {
                    "LAN_TLS"
                } else {
                    "WIRELESS_ADB"
                }),
                ..Snapshot::default()
            }),
            controls,
            stop: AtomicBool::new(false),
            live: AtomicBool::new(false),
            socket: Mutex::new(None),
            clock: Instant::now(),
            report: directory.join("bridge-latest.json"),
            call_id: options.call_id.clone(),
            rate: options.rate,
            recording: Arc::new(Tap::default()),
        });
        let session = Arc::clone(&state);
        let thread = thread::Builder::new()
            .name("voks-bridge".into())
            .spawn(move || {
                session.save();
                let result = run(&session, options, rate);
                let reached_audio = session.live.swap(false, Relaxed);
                session.recording.end(BridgeEnd::from_wire(
                    result.as_deref().map_err(String::as_str),
                ));
                if let Ok(mut socket) = session.socket.lock() {
                    *socket = None;
                }
                session.with_stats(|stats| {
                    match result {
                        Ok(message) => {
                            stats.phase = "STOPPED";
                            stats.message = Some(message);
                        }
                        Err(_) if !reached_audio && session.stopping() => {
                            stats.phase = "STOPPED";
                            stats.message = Some("STOPPED".into());
                        }
                        Err(message) => {
                            stats.phase = "ERROR";
                            stats.message = Some(message);
                        }
                    }
                    stats.tx = Levels::default();
                    stats.rx = Levels::default();
                    stats.tx_queue_ms = 0.0;
                    stats.rx_queue_ms = 0.0;
                });
                session.save();
                let suffix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                let _ = std::fs::copy(
                    &session.report,
                    session
                        .report
                        .with_file_name(format!("bridge-{suffix}.json")),
                );
            })
            .map_err(|error| error.to_string())?;
        *job = Some(Job { thread, state });
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        self.0
            .lock()
            .ok()
            .and_then(|job| job.as_ref().map(|job| job.state.snapshot()))
            .unwrap_or_default()
    }

    pub fn active(&self) -> bool {
        self.0
            .lock()
            .ok()
            .is_some_and(|job| job.as_ref().is_some_and(|job| !job.thread.is_finished()))
    }

    pub fn recording_input(&self, call_id: &str) -> Option<recording::Input> {
        let job = self.0.lock().ok()?;
        let state = &job.as_ref()?.state;
        if state.call_id.as_deref() != Some(call_id) || !state.live.load(Relaxed) || state.stopping() {
            return None;
        }
        Some(recording::Input { call_id: call_id.into(), rate: state.rate, tap: state.recording.clone() })
    }

    pub fn stop(&self) {
        if let Ok(job) = self.0.lock() {
            if let Some(job) = job.as_ref() {
                job.state.request_stop();
            }
        }
    }

    pub fn stop_for_call(&self, call_id: &str, reason: BridgeEnd) {
        if let Ok(job) = self.0.lock() {
            if let Some(job) = job
                .as_ref()
                .filter(|job| job.state.call_id.as_deref() == Some(call_id))
            {
                job.state.recording.end(reason);
                job.state.request_stop();
            }
        }
    }

    pub fn control(&self, muted: bool, rx_gain: f32, tx_gain: f32) -> Result<(), String> {
        let job = self.0.lock().map_err(|_| "Bridge lock failed")?;
        let job = job
            .as_ref()
            .filter(|job| job.state.live.load(Relaxed))
            .ok_or("Bridge is not running")?;
        job.state.controls.gains(rx_gain, tx_gain)?;
        job.state.controls.muted.store(muted, Relaxed);
        Ok(())
    }

    pub fn tone(&self) -> Result<(), String> {
        let job = self.0.lock().map_err(|_| "Bridge lock failed")?;
        let job = job
            .as_ref()
            .filter(|job| job.state.call_id.is_none() && job.state.live.load(Relaxed))
            .ok_or("Bridge is not running")?;
        job.state.controls.tone_requested.store(true, Relaxed);
        Ok(())
    }

    pub fn update_call_levels(&self, call_id: &str, rx: f32, tx: f32, processing: mic_processing::Settings) {
        if let Ok(job) = self.0.lock() {
            if let Some(job) = job.as_ref().filter(|job| job.state.call_id.as_deref() == Some(call_id)) {
                let _ = job.state.controls.gains(rx, tx);
                job.state.controls.set_processing(processing);
            }
        }
    }

    pub fn set_mute(&self, muted: bool) {
        if let Ok(job) = self.0.lock() {
            if let Some(job) = job.as_ref() {
                job.state.controls.muted.store(muted, Relaxed);
            }
        }
    }
}

impl Drop for BridgeManager {
    fn drop(&mut self) {
        if let Ok(slot) = self.0.get_mut() {
            if let Some(job) = slot.take() {
                job.state.request_stop();
                let _ = job.thread.join();
            }
        }
    }
}

pub fn phone_status(transport_id: Option<u32>) -> Result<Value, String> {
    let forward = Forward::open(transport_id)?;
    let mut socket = forward.connect().map_err(|error| error.to_string())?;
    wire::authenticate(&mut socket, forward.token(), 0, 0, 0).map_err(|error| error.to_string())?;
    let mut body = [0; wire::MAX_PAYLOAD];
    let packet = wire::read_packet(&mut socket, &mut body).map_err(|error| error.to_string())?;
    if packet.kind != wire::STATUS {
        return Err("Invalid Agent status".into());
    }
    serde_json::from_slice(&body[..packet.length]).map_err(|_| "Invalid Agent status JSON".into())
}

fn run(state: &Arc<Session>, options: BridgeOptions, rate: SampleRate) -> Result<String, String> {
    if state.stopping() {
        return Ok("STOPPED".into());
    }
    let flags = u8::from(options.isolate) | (u8::from(options.call_id.is_some()) << 1);
    let forward;
    let mut socket = if let Some(target) = &options.lan {
        let mut socket = LanSocket::connect(target.address, target.tls.clone())?;
        socket
            .negotiate(options.backend, flags, options.rate, Some(&target.session))
            .map_err(|_| "LAN_AUDIO_CONNECTION_FAILED")?;
        WireSocket::Lan(Box::new(socket))
    } else {
        forward = Forward::open(options.transport_id)?;
        let mut socket = forward.connect().map_err(|error| error.to_string())?;
        wire::authenticate(
            &mut socket,
            forward.token(),
            options.backend,
            options.rate,
            flags,
        )
        .map_err(|error| error.to_string())?;
        WireSocket::Adb(socket)
    };
    *state.socket.lock().map_err(|_| "Bridge lock failed")? = Some(
        socket
            .raw()
            .try_clone()
            .map_err(|error| error.to_string())?,
    );
    if state.stopping() {
        return Ok("STOPPED".into());
    }
    state.with_stats(|stats| stats.phase = "CHECKING_CALL");
    if let Some(call_id) = &options.call_id {
        wire::write_packet(&mut socket, wire::CALL_BIND, 0, 0, call_id.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    socket
        .read_timeout(Duration::from_secs(16))
        .map_err(|error| error.to_string())?;
    let mut body = [0; wire::MAX_PAYLOAD];
    let message = wire::read_packet(&mut socket, &mut body)
        .map_err(|error| format!("Android bridge start: {error}"))?;
    let contents = &body[..message.length];
    if message.kind == wire::END {
        return end_result(contents);
    }
    if message.kind == wire::ERROR {
        return Err(reason(contents));
    }
    if message.kind != wire::READY {
        return Err("Android did not send bridge readiness".into());
    }
    let phone: PhoneStats =
        serde_json::from_slice(contents).map_err(|_| "Android returned an invalid route report")?;
    if phone.backend != options.backend
        || phone.rate != options.rate
        || phone.tx_track_rate != options.rate
        || phone.isolation_mode != options.isolate
        || phone.call_state != "OFFHOOK"
    {
        return Err("Android bridged a different route, mode, or format than requested".into());
    }
    if state.stopping() {
        return Ok("STOPPED".into());
    }
    let audio = Duplex::open(
        options.input_id.as_deref(),
        options.output_id.as_deref(),
        options.rate,
        &state.controls,
    )?;
    audio.start()?;
    socket
        .read_timeout(Duration::from_millis(3250))
        .map_err(|error| error.to_string())?;
    let raw = socket
        .raw()
        .try_clone()
        .map_err(|error| error.to_string())?;
    let (mut input, mut output) = socket.split().map_err(|error| error.to_string())?;
    state.with_stats(|stats| {
        stats.phone = Some(phone);
        stats.rate = Some(options.rate);
        stats.input_rate = Some(audio.input_rate);
        stats.output_rate = Some(audio.output_rate);
        stats.phase = "RUNNING";
    });
    state.recording.activate();
    state.live.store(true, Relaxed);
    state.save();
    let rx = Arc::clone(&audio.rx);
    let session = Arc::clone(state);
    let samples = rate.samples_per_frame();
    let receiver = thread::Builder::new()
        .name("voks-bridge-rx".into())
        .spawn(move || receive(&mut input, &session, &rx, options.rate, samples * 2))
        .map_err(|error| error.to_string())?;
    let sending = transmit(&mut output, state, &audio, options.rate, samples, &receiver);
    drop(audio);
    let stopping = state.stopping();
    if stopping && !receiver.is_finished() {
        let _ = wire::write_packet(&mut output, wire::END, 0, 0, &[]);
    }
    if stopping || sending.is_err() {
        let until = Instant::now() + Duration::from_millis(1500);
        while !receiver.is_finished() && Instant::now() < until {
            thread::sleep(Duration::from_millis(15));
        }
    }
    if receiver.is_finished() {
        let _ = output.close_write();
    } else {
        let _ = raw.shutdown(Shutdown::Both);
    }
    let received = receiver.join().map_err(|_| "RX worker failed")?;
    if received.is_ok() {
        return received;
    }
    sending?;
    received
}

fn transmit(
    socket: &mut impl Write,
    state: &Session,
    audio: &Duplex,
    rate: u32,
    samples: usize,
    receiver: &JoinHandle<Result<String, String>>,
) -> Result<(), String> {
    let mut body = vec![0; samples * 2];
    let mut microphone = vec![0.0; samples];
    let mut processing = mic_processing::Pipeline::new(rate, state.controls.tx_gain());
    let mut sequence = 0u32;
    let started = Instant::now();
    let mut next = started + FRAME_TIME;
    let mut next_ping = started;
    let mut next_save = started;
    let mut tone = 0usize;
    let tone_samples = rate as usize * 3 / 5;
    while !state.stopping() && !receiver.is_finished() {
        if let Some(error) = state.controls.error() {
            return Err(error);
        }
        let now = Instant::now();
        if now < next {
            thread::sleep((next - now).min(Duration::from_millis(12)));
            continue;
        }
        let late_frames = (now - next).as_millis() / FRAME_TIME.as_millis();
        if late_frames > 0 {
            sequence = sequence.wrapping_add(late_frames as u32);
            state.with_stats(|stats| stats.skipped_tx_ticks += late_frames as u64);
            next += FRAME_TIME * late_frames as u32;
        }
        next += FRAME_TIME;
        if state.controls.tone_requested.swap(false, Relaxed) {
            tone = tone_samples;
        }
        let mut muted = state.controls.muted.load(Relaxed);
        let had_tone = tone > 0;
        let mut count = 0;
        if muted {
            audio.tx.clear();
        }
        for sample in &mut microphone {
            let captured = if muted { None } else { audio.tx.pop() };
            count += usize::from(captured.is_some());
            *sample = captured.unwrap_or(0.0);
        }
        processing.process(&mut microphone, state.controls.tx_gain(), muted, state.controls.processing());
        for (pair, mic) in body.chunks_exact_mut(2).zip(microphone.iter().copied()) {
            let sample = if tone > 0 {
                let position = tone_samples - tone;
                tone -= 1;
                test_sample(rate, tone_samples, position)
            } else {
                mic
            };
            pair.copy_from_slice(&pcm16(sample));
        }
        if now >= next_ping {
            wire::write_packet(socket, wire::PING, 0, state.micros(), &[])
                .map_err(|error| format!("Bridge ping: {error}"))?;
            next_ping = now + Duration::from_secs(1);
        }
        if !had_tone && state.controls.muted.load(Relaxed) {
            muted = true;
            body.fill(0);
        }
        wire::write_packet(socket, wire::AUDIO, sequence, state.micros(), &body)
            .map_err(|error| format!("Bridge TX: {error}"))?;
        state.recording.push(Side::Tx, sequence, &body, muted);
        sequence = sequence.wrapping_add(1);
        let level = Levels::pcm(&body);
        state.with_stats(|stats| {
            stats.tx = level;
            stats.highest_tx_peak = stats.highest_tx_peak.max(level.peak);
            stats.tx_frames += 1;
            if had_tone {
                stats.tx_tone_frames += 1;
            }
            if !had_tone && !muted && count > 0 {
                stats.tx_mic_frames += 1;
            }
            if !muted && !had_tone && count < samples {
                stats.tx_underruns += 1;
            }
            stats.elapsed_ms = started.elapsed().as_millis() as u64;
            stats.tx_queue_ms = audio.tx.ms();
            stats.rx_queue_ms = audio.rx.ms();
            stats.tx_overrun_samples = audio.tx.overrun_samples.load(Relaxed);
            stats.rx_overrun_samples = audio.rx.overrun_samples.load(Relaxed);
            stats.rx_underruns = audio.rx.underruns.load(Relaxed);
            stats.estimated_rx_ms = stats.rtt_ms.map(|rtt| 20.0 + rtt / 2.0 + stats.rx_queue_ms);
        });
        if now >= next_save {
            state.save();
            next_save = now + Duration::from_secs(1);
        }
    }
    Ok(())
}

fn receive(
    socket: &mut impl Read,
    state: &Session,
    output: &AudioBuffer,
    rate: u32,
    length: usize,
) -> Result<String, String> {
    let mut buffer = [0; wire::MAX_PAYLOAD];
    let mut converter = LinearResampler::new(rate, output.rate);
    let mut delay = RelativeDelay::default();
    let mut expected = 0;
    loop {
        let packet = wire::read_packet(socket, &mut buffer)
            .map_err(|error| format!("Bridge RX: {error}"))?;
        let body = &buffer[..packet.length];
        match packet.kind {
            wire::AUDIO if body.len() == length => {
                let lost = wire::sequence_gap(expected, packet.sequence);
                expected = packet.sequence.wrapping_add(1);
                let stale = delay.stale(packet.micros, state.micros());
                if !stale {
                    state.recording.push(Side::Rx, packet.sequence, body, false);
                    if lost > 0 {
                        converter.reset();
                    }
                    for pair in body.chunks_exact(2) {
                        let sample = f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0;
                        converter.push(sample, |sample| output.push(sample));
                    }
                }
                let levels = Levels::pcm(body);
                state.with_stats(|stats| {
                    stats.rx_frames += 1;
                    stats.rx_lost_frames += lost;
                    stats.rx_stale_frames += u64::from(stale);
                    stats.rx = levels;
                    stats.highest_rx_peak = stats.highest_rx_peak.max(levels.peak);
                });
            }
            wire::PONG if body.is_empty() => {
                let now = state.micros();
                if (packet.micros..=packet.micros.saturating_add(5_000_000)).contains(&now) {
                    let rtt = (now - packet.micros) as f32 / 1000.0;
                    state.with_stats(|stats| {
                        stats.rtt_ms = Some(rtt);
                        stats.max_rtt_ms =
                            Some(stats.max_rtt_ms.map_or(rtt, |current| current.max(rtt)));
                    });
                }
            }
            wire::STATUS => {
                let phone: PhoneStats =
                    serde_json::from_slice(body).map_err(|_| "Invalid phone statistics packet")?;
                state.with_stats(|stats| stats.phone = Some(phone));
            }
            wire::END => return end_result(body),
            wire::ERROR => return Err(reason(body)),
            _ => return Err("Unexpected Android bridge packet".into()),
        }
    }
}

fn end_result(body: &[u8]) -> Result<String, String> {
    let reason = reason(body);
    if matches!(reason.as_str(), "CALL_ENDED" | "STOPPED") {
        Ok(reason)
    } else {
        Err(reason)
    }
}

fn reason(bytes: &[u8]) -> String {
    if bytes.is_empty()
        || bytes.len() > 96
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'/' | b'-'))
    {
        return "ANDROID_BRIDGE_STOPPED".into();
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn test_sample(rate: u32, total: usize, position: usize) -> f32 {
    let ramp = rate as usize / 50;
    let distance = position.min(total - position - 1).min(ramp);
    let amplitude = 0.08 * distance as f32 / ramp as f32;
    amplitude * (position as f32 * TAU * 660.0 / rate as f32).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_reason_distinguishes_hangup_from_connection_loss() {
        assert_eq!(end_result(b"CALL_ENDED").as_deref(), Ok("CALL_ENDED"));
        assert_eq!(end_result(b"STOPPED").as_deref(), Ok("STOPPED"));
        assert!(end_result(b"CONTROL_CONNECTION_LOST").is_err());
        assert!(end_result(b"").is_err());
    }

    #[test]
    fn tx_tone_is_quiet_and_fades() {
        let rate = 48_000;
        let samples = 28_800;
        assert_eq!(test_sample(rate, samples, 0), 0.0);
        assert_eq!(test_sample(rate, samples, samples - 1), 0.0);
        let peak = (0..samples)
            .map(|pos| test_sample(rate, samples, pos).abs())
            .fold(0.0, f32::max);
        assert!((0.075..=0.081).contains(&peak));
    }
}
