use nnnoiseless::DenoiseState;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub denoise: bool,
    pub preamp_db: i8,
    pub gate: bool,
    pub gate_db: i8,
    pub auto_gain: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            denoise: false,
            preamp_db: 0,
            gate: false,
            gate_db: -45,
            auto_gain: false,
        }
    }
}

impl Settings {
    pub fn valid(self) -> bool {
        (-12..=18).contains(&self.preamp_db) && (-70..=-20).contains(&self.gate_db)
    }
}

fn linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

pub struct SmoothGain {
    value: f32,
    smoothing: f32,
}

impl SmoothGain {
    pub fn new(rate: u32, initial: f32) -> Self {
        Self {
            value: initial,
            smoothing: 1.0 - (-1.0 / (0.004 * rate as f32)).exp(),
        }
    }

    pub fn next(&mut self, target: f32) -> f32 {
        let difference = target - self.value;
        if difference.abs() < 0.0001 {
            self.value = target;
        } else {
            self.value += difference * self.smoothing;
        }
        self.value
    }
}

const RNNOISE_RATE: u32 = 48_000;
const RNNOISE_FRAME: usize = DenoiseState::FRAME_SIZE;
const PCM_SCALE: f32 = 32768.0;

pub struct Pipeline {
    rate: u32,
    denoiser: Option<Box<DenoiseState<'static>>>,
    gain: SmoothGain,
    gate_hold: u8,
    agc_gain: f32,
}

impl Pipeline {
    pub fn new(rate: u32, initial_gain: f32) -> Self {
        Self {
            rate,
            denoiser: None,
            gain: SmoothGain::new(rate, initial_gain),
            gate_hold: 0,
            agc_gain: 1.0,
        }
    }

    pub fn process(&mut self, frame: &mut [f32], volume: f32, muted: bool, settings: Settings) {
        if muted {
            frame.fill(0.0);
            self.gain.value = 0.0;
            self.denoiser = None;
            self.gate_hold = 0;
            self.agc_gain = 1.0;
            return;
        }
        if settings.enabled && settings.denoise && self.rate == RNNOISE_RATE {
            let denoiser = self.denoiser.get_or_insert_with(DenoiseState::new);
            let mut input = [0.0; RNNOISE_FRAME];
            let mut output = [0.0; RNNOISE_FRAME];
            for block in frame.chunks_exact_mut(RNNOISE_FRAME) {
                for (dest, sample) in input.iter_mut().zip(block.iter()) {
                    *dest = (sample * PCM_SCALE).clamp(-PCM_SCALE, PCM_SCALE - 1.0);
                }
                denoiser.process_frame(&mut output, &input);
                for (dest, sample) in block.iter_mut().zip(output) {
                    *dest = sample / PCM_SCALE;
                }
            }
        } else {
            self.denoiser = None;
        }

        let mut target = volume;
        if settings.enabled {
            let mut level = 0.0;
            if settings.gate || settings.auto_gain {
                level = (frame.iter().map(|sample| sample * sample).sum::<f32>()
                    / frame.len() as f32)
                    .sqrt();
            }
            let threshold = linear(f32::from(settings.gate_db));
            let reopen = if self.gate_hold > 0 {
                threshold * 0.71
            } else {
                threshold
            };
            if !settings.gate {
                self.gate_hold = 0;
            } else if level >= reopen {
                self.gate_hold = 5; // Approximately 100 ms of speech hold at 20 ms per frame.
            } else {
                self.gate_hold = self.gate_hold.saturating_sub(1);
            }
            let open = !settings.gate || self.gate_hold > 0;
            let preamp = linear(f32::from(settings.preamp_db));
            if settings.auto_gain {
                let requested = if open && level >= 0.004 {
                    (0.1 / (level * preamp)).clamp(0.5, 4.0)
                } else {
                    1.0
                };
                let speed = if requested < self.agc_gain {
                    0.20
                } else {
                    0.04
                };
                self.agc_gain += (requested - self.agc_gain) * speed;
            } else {
                self.agc_gain = 1.0;
            }
            target = if open {
                volume * preamp * self.agc_gain
            } else {
                0.0
            };
        } else {
            self.gate_hold = 0;
            self.agc_gain = 1.0;
        }

        for sample in frame {
            *sample *= self.gain.next(target);
            if settings.enabled {
                let excess = sample.abs() - 0.9;
                if excess > 0.0 {
                    *sample = (0.9 + 0.1 * (excess / (0.1 + excess))).copysign(*sample);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_bypass_and_mute_ignore_optional_processing() {
        let mut pipeline = Pipeline::new(48_000, 1.0);
        let config = Settings {
            denoise: true,
            gate: true,
            auto_gain: true,
            ..Settings::default()
        };
        let mut frame = [0.035; 960];
        pipeline.process(&mut frame, 1.0, false, config);
        assert_eq!(frame, [0.035; 960]);
        pipeline.process(&mut frame, 1.0, true, config);
        assert_eq!(frame, [0.0; 960]);
        frame.fill(0.035);
        pipeline.process(&mut frame, 1.0, false, config);
        assert!(frame[0] < 0.001 && frame[959] > 0.034);
    }

    #[test]
    fn preamp_gate_and_limiter_work_without_denoising() {
        let mut pipeline = Pipeline::new(48_000, 1.0);
        let config = Settings {
            enabled: true,
            preamp_db: 12,
            gate: true,
            ..Settings::default()
        };
        let mut quiet = [0.001; 960];
        pipeline.process(&mut quiet, 1.0, false, config);
        assert!(quiet[959] < 0.00001);
        let mut loud = [0.8; 960];
        pipeline.process(&mut loud, 1.0, false, config);
        assert!((0.95..1.0).contains(&loud[959]));
    }

    #[test]
    fn agc_boosts_speech_level_without_bringing_up_silent_frames() {
        let settings = Settings {
            enabled: true,
            auto_gain: true,
            ..Settings::default()
        };
        let mut pipeline = Pipeline::new(48_000, 1.0);
        for _ in 0..100 {
            pipeline.process(&mut [0.0005; 960], 1.0, false, settings);
        }
        assert_eq!(pipeline.agc_gain, 1.0);
        let mut frame = [0.04; 960];
        for _ in 0..100 {
            frame.fill(0.04);
            pipeline.process(&mut frame, 1.0, false, settings);
        }
        assert!((0.095..=0.105).contains(&frame[959]));
    }

    #[test]
    fn bypass_drops_denoiser_without_restarting_transport() {
        let mut pipeline = Pipeline::new(48_000, 1.0);
        let settings = Settings {
            enabled: true,
            denoise: true,
            ..Settings::default()
        };
        let mut frame = [0.01; 960];
        pipeline.process(&mut frame, 1.0, false, settings);
        assert!(pipeline.denoiser.is_some());
        frame.fill(0.01);
        pipeline.process(&mut frame, 1.0, false, Settings::default());
        assert!(pipeline.denoiser.is_none());
        assert_eq!(frame, [0.01; 960]);
    }

    #[test]
    fn measure_rnnoise_delay_and_cost() {
        use std::{f32::consts::TAU, time::Instant};

        let settings = Settings {
            enabled: true,
            denoise: true,
            ..Settings::default()
        };
        let mut pipeline = Pipeline::new(48_000, 1.0);
        let mut input = [0.0; 960];
        pipeline.process(&mut input, 1.0, false, settings);
        let marker = 123;
        input[marker] = 0.30;
        pipeline.process(&mut input, 1.0, false, settings);
        let (peak, amplitude) = input
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
            .unwrap();
        assert!(amplitude.abs() > 0.0 && peak >= marker);
        let algorithm_ms = (peak - marker) as f64 / 48.0;
        assert!(
            (9.5..=10.5).contains(&algorithm_ms),
            "impulse peak delay: {algorithm_ms} ms"
        );

        let mut times = Vec::with_capacity(400);
        for block in 0..400 {
            for (index, sample) in input.iter_mut().enumerate() {
                let phase = (block * 960 + index) as f32 * TAU / 48_000.0;
                *sample = 0.06 * (phase * 187.0).sin()
                    + 0.025 * (phase * 410.0).sin()
                    + 0.01 * (phase * 2_691.0).sin();
            }
            let started = Instant::now();
            pipeline.process(&mut input, 1.0, false, settings);
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_unstable_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let p95 = times[(times.len() * 95 / 100) - 1];
        println!("RNNoise impulse delay {algorithm_ms:.3} ms; processing per 20 ms frame mean {mean:.3} ms, p95 {p95:.3} ms");
    }
}
