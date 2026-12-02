use crate::profile::RecordingFormat;
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, Stream};
use flacenc::config::Encoder;
use flacenc::error::{Verified, Verify};
use flacenc::source::{Fill, FrameBuf};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

const CHANNELS: usize = 2;
const FILE_ERROR: &str = "RECORD_WRITE_FAILED";
const CODEC_ERROR: &str = "RECORD_ENCODING_FAILED";

pub struct Codec {
    file: BufWriter<File>,
    rate: u32,
    blocks: u64,
    block_size: usize,
    format: Format,
}

enum Format {
    Wav,
    Flac(Box<Flac>),
}

struct Flac {
    config: Verified<Encoder>,
    metadata: Stream,
    frame: FrameBuf,
    samples: Vec<i32>,
}

impl Codec {
    pub fn new(file: File, format: RecordingFormat, rate: u32) -> Result<Self, String> {
        let block_size = (rate / 50) as usize;
        let format = match format {
            RecordingFormat::Wav => Format::Wav,
            RecordingFormat::Flac => {
                let mut metadata =
                    Stream::new(rate as usize, CHANNELS, 16).map_err(|_| CODEC_ERROR)?;
                metadata
                    .stream_info_mut()
                    .set_block_sizes(block_size, block_size)
                    .map_err(|_| CODEC_ERROR)?;
                Format::Flac(Box::new(Flac {
                    config: Encoder::default()
                        .into_verified()
                        .map_err(|_| CODEC_ERROR)?,
                    metadata,
                    frame: FrameBuf::with_size(CHANNELS, block_size).map_err(|_| CODEC_ERROR)?,
                    samples: Vec::with_capacity(CHANNELS * block_size),
                }))
            }
        };
        let mut codec = Self {
            file: BufWriter::with_capacity(64 * 1024, file),
            rate,
            blocks: 0,
            block_size,
            format,
        };
        codec.header()?;
        codec.file.flush().map_err(|_| FILE_ERROR)?;
        Ok(codec)
    }

    fn header(&mut self) -> Result<(), String> {
        let samples = self.blocks * self.block_size as u64;
        match &mut self.format {
            Format::Wav => {
                let bytes = u32::try_from(samples * 4).map_err(|_| "RECORD_FILE_LIMIT")?;
                let header = wav_header(self.rate, bytes).ok_or("RECORD_FILE_LIMIT")?;
                self.file.write_all(&header).map_err(|_| FILE_ERROR)?;
            }
            Format::Flac(flac) => {
                flac.metadata
                    .stream_info_mut()
                    .set_total_samples(samples as usize);
                let mut bits = ByteSink::new();
                flac.metadata.write(&mut bits).map_err(|_| CODEC_ERROR)?;
                self.file
                    .write_all(bits.as_slice())
                    .map_err(|_| FILE_ERROR)?;
            }
        }
        Ok(())
    }

    pub fn write_block(&mut self, pcm: &[u8]) -> Result<(), String> {
        debug_assert_eq!(pcm.len(), self.block_size * 4);
        match &mut self.format {
            Format::Wav => {
                if (self.blocks + 1) * pcm.len() as u64 > u64::from(u32::MAX - 36) {
                    return Err("RECORD_FILE_LIMIT".into());
                }
                self.file.write_all(pcm).map_err(|_| FILE_ERROR)?;
            }
            Format::Flac(flac) => {
                flac.samples.clear();
                flac.samples.extend(
                    pcm.chunks_exact(2)
                        .map(|pair| i32::from(i16::from_le_bytes([pair[0], pair[1]]))),
                );
                flac.frame
                    .fill_interleaved(&flac.samples)
                    .map_err(|_| CODEC_ERROR)?;
                let frame = flacenc::encode_fixed_size_frame(
                    &flac.config,
                    &flac.frame,
                    self.blocks as usize,
                    flac.metadata.stream_info(),
                )
                .map_err(|_| CODEC_ERROR)?;
                let mut bits = ByteSink::new();
                frame.write(&mut bits).map_err(|_| CODEC_ERROR)?;
                self.file
                    .write_all(bits.as_slice())
                    .map_err(|_| FILE_ERROR)?;
            }
        }
        self.blocks += 1;
        Ok(())
    }

    pub fn duration(&self) -> u64 {
        self.blocks * 20
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.file.seek(SeekFrom::Start(0)).map_err(|_| FILE_ERROR)?;
        self.header()?;
        self.file.flush().map_err(|_| FILE_ERROR)?;
        self.file.get_ref().sync_all().map_err(|_| FILE_ERROR)?;
        Ok(())
    }
}

pub fn wav_header(rate: u32, bytes: u32) -> Option<[u8; 44]> {
    let mut buffer = *b"RIFF....WAVEfmt ....................data....";
    buffer[4..8].copy_from_slice(&bytes.checked_add(36)?.to_le_bytes());
    buffer[16..20].copy_from_slice(&16u32.to_le_bytes());
    buffer[20..22].copy_from_slice(&1u16.to_le_bytes());
    buffer[22..24].copy_from_slice(&2u16.to_le_bytes());
    buffer[24..28].copy_from_slice(&rate.to_le_bytes());
    buffer[28..32].copy_from_slice(&(rate * 4).to_le_bytes());
    buffer[32..34].copy_from_slice(&4u16.to_le_bytes());
    buffer[34..36].copy_from_slice(&16u16.to_le_bytes());
    buffer[40..44].copy_from_slice(&bytes.to_le_bytes());
    Some(buffer)
}
