use crate::audio::{find_device, wasapi_sample};
use crate::mic_processing::{self, SmoothGain};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use crossbeam_queue::ArrayQueue;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub struct AudioControls {
    pub muted: AtomicBool,
    pub tone_requested: AtomicBool,
    rx_gain: AtomicU32,
    tx_gain: AtomicU32,
    processing: Mutex<mic_processing::Settings>,
    error: Mutex<Option<String>>,
}

impl Default for AudioControls {
    fn default() -> Self {
        Self {
            muted: AtomicBool::new(true),
            tone_requested: AtomicBool::new(false),
            rx_gain: AtomicU32::new(1.0f32.to_bits()),
            tx_gain: AtomicU32::new(1.0f32.to_bits()),
            processing: Mutex::new(mic_processing::Settings::default()),
            error: Mutex::new(None),
        }
    }
}

impl AudioControls {
    pub fn gains(&self, rx: f32, tx: f32) -> Result<(), String> {
        if !(0.0..=2.0).contains(&rx) || !(0.0..=2.0).contains(&tx) {
            return Err("Volume must be between 0 and 200%".into());
        }
        self.rx_gain.store(rx.to_bits(), Relaxed);
        self.tx_gain.store(tx.to_bits(), Relaxed);
        Ok(())
    }

    pub fn tx_gain(&self) -> f32 {
        f32::from_bits(self.tx_gain.load(Relaxed))
    }

    pub fn processing(&self) -> mic_processing::Settings {
        *self.processing.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn set_processing(&self, settings: mic_processing::Settings) {
        *self.processing.lock().unwrap_or_else(|error| error.into_inner()) = settings;
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|error| error.clone())
    }

    fn set_error(&self, direction: &str, error: cpal::StreamError) {
        if let Ok(mut message) = self.error.lock() {
            *message = Some(format!("WASAPI {direction}: {error}"));
        }
    }
}

pub struct AudioBuffer {
    samples: ArrayQueue<f32>,
    pub overrun_samples: AtomicU64,
    pub underruns: AtomicU64,
    pub rate: u32,
}

impl AudioBuffer {
    fn new(rate: u32) -> Self {
        Self {
            samples: ArrayQueue::new((rate * 80 / 1000).max(1) as usize),
            overrun_samples: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            rate,
        }
    }

    pub fn push(&self, value: f32) {
        if self.samples.force_push(value).is_some() {
            self.overrun_samples.fetch_add(1, Relaxed);
        }
    }

    pub fn pop(&self) -> Option<f32> {
        self.samples.pop()
    }
    pub fn len(&self) -> usize {
        self.samples.len()
    }
    pub fn ms(&self) -> f32 {
        self.len() as f32 * 1000.0 / self.rate as f32
    }
    pub fn clear(&self) {
        while self.pop().is_some() {}
    }
}

pub struct Duplex {
    capture: Stream,
    playback: Stream,
    pub tx: Arc<AudioBuffer>,
    pub rx: Arc<AudioBuffer>,
    pub input_rate: u32,
    pub output_rate: u32,
}

impl Duplex {
    pub fn open(
        input: Option<&str>,
        output: Option<&str>,
        rate: u32,
        controls: &Arc<AudioControls>,
    ) -> Result<Self, String> {
        let host = cpal::default_host();
        let microphone = match input {
            Some(id) => find_device(id)?,
            None => host
                .default_input_device()
                .ok_or("No default WASAPI input device")?,
        };
        let headphones = match output {
            Some(id) => find_device(id)?,
            None => host
                .default_output_device()
                .ok_or("No default WASAPI output device")?,
        };
        let input = microphone
            .default_input_config()
            .map_err(|error| error.to_string())?;
        let output = headphones
            .default_output_config()
            .map_err(|error| error.to_string())?;
        let rx = Arc::new(AudioBuffer::new(output.sample_rate()));
        let tx = Arc::new(AudioBuffer::new(rate));
        let capture = wasapi_sample!(
            input.sample_format(),
            capture,
            &microphone,
            &input.config(),
            &tx,
            controls
        )?;
        let playback = wasapi_sample!(
            output.sample_format(),
            playback,
            &headphones,
            &output.config(),
            &rx,
            controls
        )?;
        Ok(Self {
            capture,
            playback,
            tx,
            rx,
            input_rate: input.sample_rate(),
            output_rate: output.sample_rate(),
        })
    }

    pub fn start(&self) -> Result<(), String> {
        self.playback.play().map_err(|error| error.to_string())?;
        self.capture.play().map_err(|error| error.to_string())
    }
}

fn capture<T>(
    device: &Device,
    config: &StreamConfig,
    queue: &Arc<AudioBuffer>,
    controls: &Arc<AudioControls>,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    if channels == 0 {
        return Err("WASAPI input has no channels".into());
    }
    let mut resampler = LinearResampler::new(config.sample_rate, queue.rate);
    let queue = Arc::clone(queue);
    let controls = Arc::clone(controls);
    let errors = Arc::clone(&controls);
    device
        .build_input_stream(
            config,
            move |buffer: &[T], _| {
                if controls.muted.load(Relaxed) {
                    resampler.reset();
                    return;
                }
                for frame in buffer.chunks_exact(channels) {
                    let mono = frame
                        .iter()
                        .map(|sample| finite(sample.to_sample::<f32>()))
                        .sum::<f32>()
                        / channels as f32;
                    resampler.push(mono, |sample| queue.push(sample));
                }
            },
            move |error| errors.set_error("input", error),
            None,
        )
        .map_err(|error| error.to_string())
}

fn playback<T>(
    device: &Device,
    config: &StreamConfig,
    queue: &Arc<AudioBuffer>,
    controls: &Arc<AudioControls>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    if channels == 0 {
        return Err("WASAPI output has no channels".into());
    }
    let queue = Arc::clone(queue);
    let controls = Arc::clone(controls);
    let errors = Arc::clone(&controls);
    let prefill = (config.sample_rate * 40 / 1000) as usize;
    let mut primed = false;
    let mut smoother = SmoothGain::new(
        config.sample_rate,
        f32::from_bits(controls.rx_gain.load(Relaxed)),
    );
    device
        .build_output_stream(
            config,
            move |buffer: &mut [T], _| {
                if !primed {
                    primed = queue.len() >= prefill;
                }
                let gain = f32::from_bits(controls.rx_gain.load(Relaxed));
                for frame in buffer.chunks_mut(channels) {
                    let sample = if primed {
                        match queue.pop() {
                            Some(value) => value * smoother.next(gain),
                            None => {
                                queue.underruns.fetch_add(1, Relaxed);
                                primed = false;
                                0.0
                            }
                        }
                    } else {
                        0.0
                    };
                    frame.fill(T::from_sample(sample.clamp(-1.0, 1.0)));
                }
            },
            move |error| errors.set_error("output", error),
            None,
        )
        .map_err(|error| error.to_string())
}

pub struct LinearResampler {
    from: u64,
    to: u64,
    next: u64,
    last: Option<f32>,
}

impl LinearResampler {
    pub fn new(from: u32, to: u32) -> Self {
        assert!(from > 0 && to > 0);
        Self {
            from: u64::from(from),
            to: u64::from(to),
            next: 0,
            last: None,
        }
    }

    pub fn reset(&mut self) {
        self.last = None;
    }

    pub fn push(&mut self, current: f32, mut emit: impl FnMut(f32)) {
        if self.from == self.to {
            emit(current);
            return;
        }
        let Some(previous) = self.last.replace(current) else {
            emit(current);
            self.next = self.from;
            return;
        };
        while self.next <= self.to {
            let ratio = self.next as f32 / self.to as f32;
            emit(previous + (current - previous) * ratio);
            self.next += self.from;
        }
        self.next -= self.to;
    }
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct Levels {
    pub rms: f32,
    pub peak: f32,
}

impl Levels {
    pub fn pcm(frame: &[u8]) -> Self {
        let mut energy = 0.0f32;
        let mut peak = 0.0f32;
        for pair in frame.chunks_exact(2) {
            let sample = f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0;
            energy += sample * sample;
            peak = peak.max(sample.abs());
        }
        Self {
            peak,
            rms: (energy / (frame.len() / 2).max(1) as f32).sqrt(),
        }
    }
}

pub fn pcm16(value: f32) -> [u8; 2] {
    let clipped = finite(value).clamp(-1.0, 1.0);
    let sample = (clipped * 32768.0) as i16;
    sample.to_le_bytes()
}

fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_preserves_phase_across_blocks() {
        let mut converter = LinearResampler::new(48_000, 16_000);
        let mut got = Vec::new();
        for data in [[0.0, 1.0], [2.0, 3.0], [4.0, 5.0], [6.0, 7.0]] {
            for value in data {
                converter.push(value, |sample| got.push(sample));
            }
        }
        assert_eq!(got, [0.0, 3.0, 6.0]);
        let mut up = LinearResampler::new(8_000, 16_000);
        let mut got = Vec::new();
        up.push(0.0, |sample| got.push(sample));
        up.push(1.0, |sample| got.push(sample));
        assert_eq!(got, [0.0, 0.5, 1.0]);
    }

    #[test]
    fn queue_stays_bounded_and_prefers_recent_audio() {
        let queue = AudioBuffer::new(8_000);
        for i in 0..800 {
            queue.push(i as f32);
        }
        assert_eq!(queue.len(), 640);
        assert_eq!(queue.pop(), Some(160.0));
        assert_eq!(queue.overrun_samples.load(Relaxed), 160);
    }

    #[test]
    fn audio_level_and_pcm_are_deterministic() {
        assert_eq!(pcm16(-1.6), i16::MIN.to_le_bytes());
        assert_eq!(pcm16(1.6), i16::MAX.to_le_bytes());
        let level = Levels::pcm(&[0, 64, 0, 192]);
        assert_eq!((level.rms, level.peak), (0.5, 0.5));
    }
}
