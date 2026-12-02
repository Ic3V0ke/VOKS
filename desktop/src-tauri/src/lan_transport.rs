use crate::lan_identity::{pin, Pin};
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio_rustls::{client::TlsStream, TlsConnector};

const LAN_MAGIC: &[u8; 8] = b"VOKSLN03";
const DIAL_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_millis(650);
type Tls = TlsStream<tokio::net::TcpStream>;
type AudioStreams = (Box<dyn Read + Send>, Box<dyn BridgeOutput>);

#[derive(Clone)]
pub struct LanAudioTarget {
    pub address: SocketAddr,
    pub tls: Arc<ClientConfig>,
    pub session: String,
}

pub enum WireSocket {
    Adb(TcpStream),
    Lan(Box<LanSocket>),
}

pub trait BridgeOutput: Write + Send {
    fn close_write(&mut self) -> io::Result<()>;
}

impl BridgeOutput for TcpStream {
    fn close_write(&mut self) -> io::Result<()> {
        self.shutdown(Shutdown::Write)
    }
}

pub struct LanSocket {
    raw: TcpStream,
    read: LanRead,
    write: LanWrite,
    pub peer: Pin,
}
struct LanRead {
    half: ReadHalf<Tls>,
    timeout: Duration,
}
struct LanWrite {
    half: WriteHalf<Tls>,
}

impl LanSocket {
    pub fn connect(address: SocketAddr, client: Arc<ClientConfig>) -> Result<Self, String> {
        let socket = TcpStream::connect_timeout(&address, DIAL_TIMEOUT)
            .map_err(|_| "LAN_CONNECTION_FAILED")?;
        socket
            .set_nodelay(true)
            .map_err(|_| "LAN_CONNECTION_FAILED")?;
        socket
            .set_nonblocking(true)
            .map_err(|_| "LAN_CONNECTION_FAILED")?;
        let raw = socket.try_clone().map_err(|_| "LAN_CONNECTION_FAILED")?;
        let stream = tauri::async_runtime::block_on(async {
            let socket =
                tokio::net::TcpStream::from_std(socket).map_err(|_| "LAN_CONNECTION_FAILED")?;
            let name = ServerName::try_from("voks.local").expect("valid TLS routing name");
            tokio::time::timeout(
                DIAL_TIMEOUT,
                TlsConnector::from(client).connect(name, socket),
            )
            .await
            .map_err(|_| "LAN_CONNECTION_TIMEOUT")?
            .map_err(|_| "LAN_TLS_REJECTED")
        })?;
        let cert = stream
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|chain| chain.first())
            .ok_or("LAN_TLS_REJECTED")?;
        let peer = pin(cert.as_ref());
        let (reader, writer) = tokio::io::split(stream);
        Ok(Self {
            raw,
            read: LanRead {
                half: reader,
                timeout: Duration::from_secs(3),
            },
            write: LanWrite { half: writer },
            peer,
        })
    }

    pub fn negotiate(
        &mut self,
        backend: u8,
        flags: u8,
        rate: u32,
        session: Option<&str>,
    ) -> io::Result<()> {
        let mut header = [0; 14];
        header[..8].copy_from_slice(LAN_MAGIC);
        header[8] = backend;
        header[9] = flags;
        header[10..].copy_from_slice(&rate.to_le_bytes());
        self.write_all(&header)?;
        if let Some(session) = session {
            self.write_all(session.as_bytes())?;
        }
        self.flush()
    }

    pub fn set_read_timeout(&mut self, timeout: Duration) {
        self.read.timeout = timeout;
    }
}

impl WireSocket {
    pub fn raw(&self) -> &TcpStream {
        match self {
            Self::Adb(socket) => socket,
            Self::Lan(socket) => &socket.raw,
        }
    }

    pub fn read_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        match self {
            Self::Adb(socket) => socket.set_read_timeout(Some(timeout)),
            Self::Lan(socket) => {
                socket.set_read_timeout(timeout);
                Ok(())
            }
        }
    }

    pub fn split(self) -> io::Result<AudioStreams> {
        match self {
            Self::Adb(socket) => Ok((Box::new(socket.try_clone()?), Box::new(socket))),
            Self::Lan(socket) => Ok((Box::new(socket.read), Box::new(socket.write))),
        }
    }
}

impl Read for WireSocket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Adb(socket) => socket.read(buffer),
            Self::Lan(socket) => socket.read(buffer),
        }
    }
}

impl Write for WireSocket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Self::Adb(socket) => socket.write(buffer),
            Self::Lan(socket) => socket.write(buffer),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Adb(socket) => socket.flush(),
            Self::Lan(socket) => socket.flush(),
        }
    }
}

impl Read for LanSocket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.read.read(buffer)
    }
}
impl Write for LanSocket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.write.write(buffer)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.write.flush()
    }
}
impl Read for LanRead {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(self.timeout, self.half.read(buffer))
                .await
                .map_err(io::Error::from)?
        })
    }
}
impl Write for LanWrite {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(WRITE_TIMEOUT, self.half.write(buffer))
                .await
                .map_err(io::Error::from)?
        })
    }
    fn flush(&mut self) -> io::Result<()> {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(WRITE_TIMEOUT, self.half.flush())
                .await
                .map_err(io::Error::from)?
        })
    }
}

impl BridgeOutput for LanWrite {
    fn close_write(&mut self) -> io::Result<()> {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(WRITE_TIMEOUT, self.half.shutdown())
                .await
                .map_err(io::Error::from)?
        })
    }
}
