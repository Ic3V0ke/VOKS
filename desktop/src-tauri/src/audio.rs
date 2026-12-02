use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, DeviceDescription, DeviceId, FromSample, Sample, SampleFormat, SizedSample, Stream,
    StreamConfig,
};
use serde::Serialize;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub(crate) id: String,
    name: String,
    is_default: bool,
}

#[derive(Serialize)]
pub struct Endpoints {
    pub(crate) inputs: Vec<Endpoint>,
    pub(crate) outputs: Vec<Endpoint>,
}

#[derive(Serialize, Default)]
pub struct MeterReading {
    running: bool,
    receiving: bool,
    peak: f32,
}

pub trait AudioCapture {
    fn start_meter(&self, id: &str) -> Result<(), String>;
    fn read_meter(&self) -> Result<MeterReading, String>;
    fn stop_meter(&self);
}

pub trait AudioPlayback {
    fn play_probe_tone(&self, id: &str) -> Result<(), String>;
}

#[derive(Default, Clone)]
pub struct WindowsAudio {
    capture: Arc<Mutex<Option<MeterStream>>>,
    tone_lock: Arc<Mutex<()>>,
}

#[derive(Default)]
struct Meter {
    peak: AtomicU32,
    received: AtomicBool,
    error: Mutex<Option<String>>,
}

struct MeterStream {
    _stream: Stream,
    meter: Arc<Meter>,
}

macro_rules! wasapi_sample {
    ($format:expr, $operation:ident, $($argument:expr),+ $(,)?) => {
        match $format {
            SampleFormat::F32 => $operation::<f32>($($argument),+),
            SampleFormat::I16 => $operation::<i16>($($argument),+),
            SampleFormat::I24 => $operation::<cpal::I24>($($argument),+),
            SampleFormat::I32 => $operation::<i32>($($argument),+),
            SampleFormat::I64 => $operation::<i64>($($argument),+),
            SampleFormat::U8 => $operation::<u8>($($argument),+),
            SampleFormat::U24 => $operation::<cpal::U24>($($argument),+),
            format => Err(format!("Unsupported WASAPI sample format: {format}")),
        }
    };
}
pub(crate) use wasapi_sample;

pub fn endpoints() -> Result<Endpoints, String> {
    let host = cpal::default_host();
    let default_in = host
        .default_input_device()
        .and_then(|device| device.id().ok());
    let default_out = host
        .default_output_device()
        .and_then(|device| device.id().ok());
    let inputs = host.input_devices().map_err(|error| error.to_string())?;
    let outputs = host.output_devices().map_err(|error| error.to_string())?;
    Ok(Endpoints {
        inputs: describe(inputs, default_in.as_ref()),
        outputs: describe(outputs, default_out.as_ref()),
    })
}

fn describe(devices: impl Iterator<Item = Device>, default: Option<&DeviceId>) -> Vec<Endpoint> {
    devices
        .filter_map(|device| {
            let id = device.id().ok()?;
            let name = device
                .description()
                .map(|description| endpoint_label(&description))
                .unwrap_or_else(|_| "WASAPI".to_owned());
            Some(Endpoint {
                is_default: Some(&id) == default,
                id: id.to_string(),
                name,
            })
        })
        .collect()
}

fn endpoint_label(description: &DeviceDescription) -> String {
    // CPAL's WASAPI backend stores Windows' full friendly name as its first extra line.
    if let Some(name) = description
        .extended()
        .first()
        .filter(|name| !name.trim().is_empty())
    {
        return name.clone();
    }
    let name = description.name();
    match description
        .driver()
        .map(str::trim)
        .filter(|driver| !driver.is_empty())
    {
        Some(interface) if !name.to_lowercase().contains(&interface.to_lowercase()) => {
            format!("{name} ({interface})")
        }
        _ => name.to_owned(),
    }
}

pub(crate) fn find_device(id: &str) -> Result<Device, String> {
    let id = id.parse::<DeviceId>().map_err(|error| error.to_string())?;
    cpal::default_host()
        .device_by_id(&id)
        .ok_or_else(|| "The selected WASAPI device is no longer available.".into())
}

impl AudioCapture for WindowsAudio {
    fn start_meter(&self, id: &str) -> Result<(), String> {
        let mut current = self
            .capture
            .lock()
            .map_err(|_| "Audio state lock failed.")?;
        *current = None;
        let device = find_device(id)?;
        let config = device
            .default_input_config()
            .map_err(|error| error.to_string())?;
        let meter = Arc::new(Meter::default());
        let stream = wasapi_sample!(
            config.sample_format(),
            start_input,
            &device,
            &config.config(),
            &meter
        )?;
        stream.play().map_err(|error| error.to_string())?;
        *current = Some(MeterStream {
            _stream: stream,
            meter,
        });
        Ok(())
    }

    fn read_meter(&self) -> Result<MeterReading, String> {
        let mut capture = self
            .capture
            .lock()
            .map_err(|_| "Audio state lock failed.")?;
        let Some(active) = capture.as_ref() else {
            return Ok(MeterReading::default());
        };
        let meter = &active.meter;
        let error = meter
            .error
            .lock()
            .map_err(|_| "Audio error state lock failed.")?
            .take();
        if let Some(error) = error {
            *capture = None;
            return Err(error);
        }
        Ok(MeterReading {
            running: true,
            receiving: meter.received.load(Ordering::Relaxed),
            peak: f32::from_bits(meter.peak.swap(0, Ordering::Relaxed)),
        })
    }

    fn stop_meter(&self) {
        if let Ok(mut capture) = self.capture.lock() {
            *capture = None;
        }
    }
}

fn start_input<T>(
    device: &Device,
    config: &StreamConfig,
    meter: &Arc<Meter>,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let levels = Arc::clone(meter);
    let errors = Arc::clone(meter);
    device
        .build_input_stream(
            config,
            move |samples: &[T], _| {
                levels
                    .peak
                    .fetch_max(peak(samples).to_bits(), Ordering::Relaxed);
                if !samples.is_empty() {
                    levels.received.store(true, Ordering::Relaxed);
                }
            },
            move |error| {
                if let Ok(mut message) = errors.error.lock() {
                    *message = Some(error.to_string());
                }
            },
            None,
        )
        .map_err(|error| error.to_string())
}

fn peak<T>(samples: &[T]) -> f32
where
    T: Sample,
    f32: FromSample<T>,
{
    samples
        .iter()
        .map(|sample| sample.to_sample::<f32>().abs())
        .filter(|value| value.is_finite())
        .fold(0.0, f32::max)
        .min(1.0)
}

impl AudioPlayback for WindowsAudio {
    fn play_probe_tone(&self, id: &str) -> Result<(), String> {
        self.play_test_tone(id)
    }
}

impl WindowsAudio {
    fn play_test_tone(&self, id: &str) -> Result<(), String> {
        let _active = self
            .tone_lock
            .try_lock()
            .map_err(|_| "The test tone is already running.")?;
        let device = find_device(id)?;
        let config = device
            .default_output_config()
            .map_err(|error| error.to_string())?;
        let (sender, finished) = mpsc::sync_channel(2);
        let stream = wasapi_sample!(
            config.sample_format(),
            start_output,
            &device,
            &config.config(),
            sender,
            1.0
        )?;
        stream.play().map_err(|error| error.to_string())?;
        finished
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "No WASAPI output callback completed.")??;
        std::thread::sleep(Duration::from_millis(120));
        drop(stream);
        Ok(())
    }
}

fn start_output<T>(
    device: &Device,
    config: &StreamConfig,
    completion: mpsc::SyncSender<Result<(), String>>,
    gain: f32,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let mut tone = Tone::new(config.sample_rate);
    let errors = completion.clone();
    let mut completed = false;
    device
        .build_output_stream(
            config,
            move |samples: &mut [T], _| {
                for frame in samples.chunks_mut(channels) {
                    frame.fill(T::from_sample(tone.next() * gain));
                }
                if tone.done() && !completed {
                    let _ = completion.try_send(Ok(()));
                    completed = true;
                }
            },
            move |error| {
                let _ = errors.try_send(Err(error.to_string()));
            },
            None,
        )
        .map_err(|error| error.to_string())
}

struct Tone {
    sample_rate: u32,
    cursor: u32,
    frames: u32,
    fade: u32,
}

impl Tone {
    fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            cursor: 0,
            frames: sample_rate * 3 / 5,
            fade: (sample_rate / 80).max(1),
        }
    }

    fn done(&self) -> bool {
        self.cursor >= self.frames
    }

    fn next(&mut self) -> f32 {
        if self.done() {
            return 0.0;
        }
        let distance = self
            .cursor
            .min(self.frames - self.cursor - 1)
            .min(self.fade);
        let envelope = distance as f32 / self.fade as f32;
        let phase = self.cursor as f32 * (TAU * 440.0 / self.sample_rate as f32);
        self.cursor += 1;
        0.14 * envelope * phase.sin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_silence_and_floating_gain() {
        assert_eq!(peak(&[128u8; 8]), 0.0);
        assert_eq!(peak(&[f32::NAN, -0.75, 0.125]), 0.75);
        assert_eq!(peak(&[1.2f32]), 1.0);
    }

    #[test]
    fn tone_has_fades_bounded_gain_and_a_finite_length() {
        let mut tone = Tone::new(8_000);
        let samples: Vec<_> = (0..4_800).map(|_| tone.next()).collect();
        assert_eq!(samples[0], 0.0);
        assert_eq!(samples[4_799], 0.0);
        let loudest = peak(&samples);
        assert!((0.13..=0.14).contains(&loudest));
        assert_eq!(tone.next(), 0.0);
        assert!(tone.done());
    }

    #[test]
    fn wasapi_lists_hardware_without_starting_a_stream() {
        let devices = endpoints().expect("WASAPI enumeration");
        eprintln!(
            "WASAPI inputs={}, outputs={}",
            devices.inputs.len(),
            devices.outputs.len()
        );
        for (direction, endpoints) in [("input", &devices.inputs), ("output", &devices.outputs)] {
            for endpoint in endpoints {
                eprintln!(
                    "{direction}: {}{}",
                    endpoint.name,
                    if endpoint.is_default {
                        " [default]"
                    } else {
                        ""
                    }
                );
            }
        }
        assert!(devices
            .inputs
            .iter()
            .chain(&devices.outputs)
            .all(|endpoint| !endpoint.id.is_empty()));
    }

    #[test]
    fn wasapi_uses_friendly_name_to_distinguish_devices() {
        let fifine = cpal::DeviceDescriptionBuilder::new("Микрофон")
            .driver("fifine Microphone")
            .add_extended_line("Микрофон (fifine Microphone)")
            .build();
        let g435 = cpal::DeviceDescriptionBuilder::new("Микрофон")
            .driver("G435 Wireless Gaming Headset")
            .build();
        assert_eq!(endpoint_label(&fifine), "Микрофон (fifine Microphone)");
        assert_eq!(
            endpoint_label(&g435),
            "Микрофон (G435 Wireless Gaming Headset)"
        );
    }
}
