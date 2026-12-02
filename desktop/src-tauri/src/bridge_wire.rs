use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::io::{self, Read, Write};

pub const AUDIO: u8 = 1;
pub const PING: u8 = 2;
pub const PONG: u8 = 3;
pub const STATUS: u8 = 4;
pub const READY: u8 = 5;
pub const END: u8 = 6;
pub const ERROR: u8 = 7;
pub const CALL_COMMAND: u8 = 8;
pub const CALL_REPLY: u8 = 9;
pub const CALL_BIND: u8 = 10;
pub const CALL_EVENT: u8 = 11;
pub const LINK_READY: u8 = 12;
pub const MAX_PAYLOAD: usize = 4096;
const HEADER_BYTES: usize = 15;
const MAGIC: &[u8; 8] = b"VOKSAB01";

type HmacSha256 = Hmac<Sha256>;

pub fn authenticate(
    stream: &mut (impl Read + Write),
    token: &[u8; 32],
    backend: u8,
    rate: u32,
    flags: u8,
) -> io::Result<()> {
    let mut challenge = [0; 40];
    stream.read_exact(&mut challenge)?;
    if &challenge[..8] != MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Unknown Agent bridge version",
        ));
    }
    let mut message = [0; 38];
    message[0] = backend;
    message[1] = flags;
    message[2..6].copy_from_slice(&rate.to_le_bytes());
    let request = mac(token, 1, &challenge[8..], &message[..6])
        .finalize()
        .into_bytes();
    message[6..].copy_from_slice(&request);
    stream.write_all(&message)?;
    let mut proof = [0; 32];
    stream.read_exact(&mut proof)?;
    mac(token, 2, &challenge[8..], &message[..6])
        .verify_slice(&proof)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Agent authentication failed",
            )
        })
}

fn mac(token: &[u8; 32], side: u8, challenge: &[u8], config: &[u8]) -> HmacSha256 {
    let mut auth = HmacSha256::new_from_slice(token).expect("fixed HMAC key size");
    auth.update(MAGIC);
    auth.update(&[side]);
    auth.update(challenge);
    auth.update(config);
    auth
}

pub struct Packet {
    pub kind: u8,
    pub sequence: u32,
    pub micros: u64,
    pub length: usize,
}

pub fn read_packet(stream: &mut impl Read, contents: &mut [u8]) -> io::Result<Packet> {
    let mut header = [0; HEADER_BYTES];
    stream.read_exact(&mut header)?;
    let packet = Packet {
        kind: header[0],
        sequence: u32::from_le_bytes(header[1..5].try_into().unwrap()),
        micros: u64::from_le_bytes(header[5..13].try_into().unwrap()),
        length: usize::from(u16::from_le_bytes(header[13..15].try_into().unwrap())),
    };
    if packet.length > contents.len()
        || packet.length > MAX_PAYLOAD
        || packet.micros > i64::MAX as u64
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid bridge packet",
        ));
    }
    stream.read_exact(&mut contents[..packet.length])?;
    Ok(packet)
}

pub fn write_packet(
    stream: &mut impl Write,
    kind: u8,
    sequence: u32,
    micros: u64,
    contents: &[u8],
) -> io::Result<()> {
    if contents.len() > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Bridge payload too large",
        ));
    }
    let mut buffer = [0; HEADER_BYTES + MAX_PAYLOAD];
    buffer[0] = kind;
    buffer[1..5].copy_from_slice(&sequence.to_le_bytes());
    buffer[5..13].copy_from_slice(&micros.to_le_bytes());
    buffer[13..15].copy_from_slice(&(contents.len() as u16).to_le_bytes());
    let length = HEADER_BYTES + contents.len();
    buffer[HEADER_BYTES..length].copy_from_slice(contents);
    stream.write_all(&buffer[..length])?;
    stream.flush()
}

#[derive(Default)]
pub struct RelativeDelay(Option<i64>);

impl RelativeDelay {
    pub fn stale(&mut self, sent: u64, now: u64) -> bool {
        let offset = now as i64 - sent as i64;
        let baseline = self.0.map_or(offset, |previous| previous.min(offset));
        self.0 = Some(baseline);
        offset.saturating_sub(baseline) > 80_000
    }
}

pub fn sequence_gap(expected: u32, received: u32) -> u64 {
    let delta = received.wrapping_sub(expected);
    if delta <= i32::MAX as u32 {
        u64::from(delta)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_roundtrip_and_reject_malformed_lengths() {
        let mut bytes = Vec::new();
        write_packet(&mut bytes, AUDIO, u32::MAX, 91, &[1, 2, 3]).unwrap();
        let mut contents = [0; 3];
        let packet = read_packet(&mut bytes.as_slice(), &mut contents).unwrap();
        assert_eq!(
            (packet.kind, packet.sequence, packet.micros, contents),
            (AUDIO, u32::MAX, 91, [1, 2, 3])
        );
        assert!(read_packet(&mut bytes.as_slice(), &mut [0]).is_err());
        assert!(read_packet(&mut &bytes[..bytes.len() - 1], &mut contents).is_err());
    }

    #[test]
    fn sequence_wrap_and_relative_jitter() {
        assert_eq!(sequence_gap(u32::MAX, 1), 2);
        assert_eq!(sequence_gap(4, 3), 0);
        let mut delay = RelativeDelay::default();
        assert!(!delay.stale(1_000_000, 10));
        assert!(delay.stale(1_020_000, 120_011));
        assert!(!delay.stale(1_120_000, 120_012));
    }

    #[test]
    fn authentication_binds_direction_and_settings() {
        let key = [13; 32];
        let client = mac(&key, 1, &[7; 32], &[1, 1, 128, 187, 0, 0])
            .finalize()
            .into_bytes();
        assert!(mac(&key, 1, &[7; 32], &[1, 1, 128, 187, 0, 0])
            .verify_slice(&client)
            .is_ok());
        assert!(mac(&key, 2, &[7; 32], &[1, 1, 128, 187, 0, 0])
            .verify_slice(&client)
            .is_err());
        assert!(mac(&key, 1, &[7; 32], &[1, 0, 128, 187, 0, 0])
            .verify_slice(&client)
            .is_err());
    }
}
