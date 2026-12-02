#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SampleRate {
    Hz8000 = 8_000,
    Hz16000 = 16_000,
    Hz48000 = 48_000,
}

impl SampleRate {
    pub fn samples_per_frame(self) -> usize {
        self as usize / 50
    }
}

impl TryFrom<u32> for SampleRate {
    type Error = &'static str;

    fn try_from(rate: u32) -> Result<Self, Self::Error> {
        match rate {
            8_000 => Ok(Self::Hz8000),
            16_000 => Ok(Self::Hz16000),
            48_000 => Ok(Self::Hz48000),
            _ => Err("Invalid bridge sample rate"),
        }
    }
}

/// One 20 ms frame of mono PCM16 in the sender's sample clock.
pub struct AudioFrame {
    pub rate: SampleRate,
    pub sequence: u32,
    pub sample_index: u64,
    samples: Box<[i16]>,
}

impl AudioFrame {
    pub fn new(
        rate: SampleRate,
        sequence: u32,
        sample_index: u64,
        samples: Box<[i16]>,
    ) -> Result<Self, &'static str> {
        if samples.len() != rate.samples_per_frame() {
            return Err("PCM16 mono requires exactly 20 ms of samples");
        }
        Ok(Self {
            rate,
            sequence,
            sample_index,
            samples,
        })
    }

    pub fn samples(&self) -> &[i16] {
        &self.samples
    }
}

pub trait AudioTransport {
    type Error;
    fn send(&mut self, frame: &AudioFrame) -> Result<(), Self::Error>;
    fn receive(&mut self) -> Result<Option<AudioFrame>, Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_all_mono_frame_sizes() {
        for (rate, expected) in [
            (SampleRate::Hz8000, 160),
            (SampleRate::Hz16000, 320),
            (SampleRate::Hz48000, 960),
        ] {
            let frame = AudioFrame::new(rate, 7, 0, vec![0; expected].into_boxed_slice()).unwrap();
            assert_eq!(frame.samples().len(), expected);
            assert!(AudioFrame::new(rate, 7, 0, vec![0; expected - 1].into_boxed_slice()).is_err());
        }
    }
}
