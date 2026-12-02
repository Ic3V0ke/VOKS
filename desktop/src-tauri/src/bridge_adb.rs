use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::env;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SHIZUKU_START: &str = "/sdcard/Android/data/moe.shizuku.privileged.api/start.sh";

#[derive(Clone)]
struct Adb {
    program: PathBuf,
    transport: Option<u32>,
    device: Option<String>,
}

impl Adb {
    fn detect(transport: Option<u32>) -> Result<Self, String> {
        if transport.is_some_and(|id| id == 0 || id > i32::MAX as u32) {
            return Err("Invalid ADB transport ID".into());
        }
        let local = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let configured = local
            .as_ref()
            .and_then(|path| std::fs::read(path.join("VOKS/tools.json")).ok())
            .and_then(|bytes| serde_json::from_slice::<Tools>(&bytes).ok());
        let from_path = env::var_os("PATH").into_iter().flat_map(|paths| {
            env::split_paths(&paths)
                .map(|path| path.join("adb.exe"))
                .collect::<Vec<_>>()
        });
        let from_sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .into_iter()
            .filter_map(env::var_os)
            .map(|path| PathBuf::from(path).join("platform-tools/adb.exe"));
        let candidates = env::var_os("VOKS_ADB")
            .map(PathBuf::from)
            .into_iter()
            .chain(from_path)
            .chain(configured.and_then(|tools| tools.adb_path))
            .chain(from_sdk)
            .chain(local.map(|path| path.join("Android/Sdk/platform-tools/adb.exe")));
        let program = candidates
            .into_iter()
            .find(|path| path.is_absolute() && path.is_file())
            .ok_or("ADB_NOT_FOUND. Configure VOKS_ADB or run setup.ps1.")?;
        Ok(Self {
            program,
            transport,
            device: None,
        })
    }

    fn run(&self, arguments: &[&str], timeout: Duration) -> io::Result<Output> {
        self.command(arguments, timeout, true)
    }

    fn command(&self, arguments: &[&str], timeout: Duration, scoped: bool) -> io::Result<Output> {
        let mut command = Command::new(&self.program);
        command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if scoped {
            if let Some(id) = self.transport {
                command.arg("-t").arg(id.to_string());
            } else {
                command.arg("-e");
            }
        }
        let mut child = command.args(arguments).spawn()?;
        let started = Instant::now();
        loop {
            if child.try_wait()?.is_some() {
                return child.wait_with_output();
            }
            if started.elapsed() > timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "ADB command timed out",
                ));
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    fn listed_wireless(&self, timeout: Duration) -> Result<Vec<WirelessTransport>, String> {
        // Starting the SDK's ADB server also starts mDNS for hosts already paired with it.
        let list = self
            .command(&["devices", "-l"], timeout, false)
            .map_err(|error| error.to_string())?;
        if !list.status.success() {
            return Err("WIRELESS_ADB_NOT_CONNECTED".into());
        }
        Ok(wireless_transports(&String::from_utf8_lossy(&list.stdout)))
    }

    fn pick_wireless_transport(
        mut self,
        timeout: Duration,
        remembered: Option<&RememberedPhone>,
    ) -> Result<Self, String> {
        let mut devices = self.listed_wireless(timeout)?;
        if let Some(id) = self.transport {
            self.device = devices
                .into_iter()
                .find(|peer| peer.id == id)
                .map(|peer| peer.name);
            return Ok(self);
        }
        if devices.is_empty() {
            if let Some(address) = remembered.and_then(|peer| self.remembered_address(peer)) {
                let _ = self.command(
                    &["connect", &address.to_string()],
                    Duration::from_secs(3),
                    false,
                );
                devices = self.listed_wireless(timeout)?;
            }
        }
        match devices.as_slice() {
            [peer] => {
                self.transport = Some(peer.id);
                self.device = Some(peer.name.clone());
            }
            [] => return Err("WIRELESS_ADB_NOT_CONNECTED".into()),
            _ => return Err("MULTIPLE_WIRELESS_DEVICES".into()),
        }
        Ok(self)
    }

    fn advertised(&self) -> Vec<(String, SocketAddr)> {
        self.command(&["mdns", "services"], Duration::from_secs(2), false)
            .ok()
            .filter(|result| result.status.success())
            .map(|result| advertised_peers(&String::from_utf8_lossy(&result.stdout)))
            .unwrap_or_default()
    }

    fn remembered_address(&self, phone: &RememberedPhone) -> Option<SocketAddr> {
        phone
            .service_fingerprint
            .as_ref()
            .and_then(|saved| {
                self.advertised()
                    .into_iter()
                    .find(|(service, _)| &service_fingerprint(service) == saved)
                    .map(|(_, address)| address)
            })
            .or_else(|| phone.address.filter(|address| is_local(*address)))
    }

    fn active_peer_address(&self) -> Option<SocketAddr> {
        let output = self
            .run(
                &[
                    "shell", "ip", "-4", "-o", "addr", "show", "dev", "wlan0", "scope", "global",
                ],
                Duration::from_secs(2),
            )
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let ip = String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| {
                let (_, address) = line.split_once(" inet ")?;
                address.split_once('/')?.0.parse::<Ipv4Addr>().ok()
            })?;
        let socket = env::var("ADB_SERVER_SOCKET").unwrap_or_else(|_| "tcp:127.0.0.1:5037".into());
        let server_port = socket
            .strip_prefix("tcp:127.0.0.1:")
            .or_else(|| socket.strip_prefix("tcp:localhost:"))?
            .parse::<u16>()
            .ok()?;
        local_adb_peer(ip, server_port)
    }

    fn start_shizuku_if_stopped(&self) {
        let timeout = Duration::from_secs(3);
        let Ok(found) = self.run(&["shell", "pidof", "shizuku_server"], timeout) else {
            return;
        };
        if found.status.code() != Some(1) || !found.stdout.is_empty() || !found.stderr.is_empty() {
            return;
        }
        let Ok(script) = self.run(&["shell", "test", "-r", SHIZUKU_START], timeout) else {
            return;
        };
        if script.status.success() {
            let _ = self.run(&["shell", "sh", SHIZUKU_START], Duration::from_secs(7));
        }
    }
}

struct WirelessTransport {
    id: u32,
    name: String,
}

fn wireless_transports(output: &str) -> Vec<WirelessTransport> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let device = fields.next()?;
            if fields.next()? != "device" {
                return None;
            }
            let tcp = device
                .rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
            if !tcp
                && !device
                    .trim_end_matches('.')
                    .ends_with("._adb-tls-connect._tcp")
            {
                return None;
            }
            let id = fields
                .find_map(|field| field.strip_prefix("transport_id:")?.parse::<u32>().ok())?;
            Some(WirelessTransport {
                id,
                name: device.to_owned(),
            })
        })
        .collect()
}

const TLS_SERVICE: &str = "_adb-tls-connect._tcp";

fn advertised_peers(output: &str) -> Vec<(String, SocketAddr)> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            if fields.next()?.trim_end_matches('.') != TLS_SERVICE {
                return None;
            }
            let address = fields
                .next()?
                .parse()
                .ok()
                .filter(|address| is_local(*address))?;
            Some((service_fingerprint_input(name).to_owned(), address))
        })
        .collect()
}

fn is_local(address: SocketAddr) -> bool {
    address.port() != 0
        && match address.ip() {
            std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
            std::net::IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local(),
        }
}

fn local_adb_peer(ip: Ipv4Addr, server_port: u16) -> Option<SocketAddr> {
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB,
        MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_PID_ALL,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    let mut bytes = 0;
    // The first Win32 call returns the required buffer size. A u32 buffer also aligns each row.
    unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut bytes,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        );
    }
    if bytes == 0 || bytes > 4_194_304 {
        return None;
    }
    let mut storage = vec![0u32; (bytes as usize).div_ceil(size_of::<u32>())];
    let result = unsafe {
        GetExtendedTcpTable(
            storage.as_mut_ptr().cast(),
            &mut bytes,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    if result != 0 {
        return None;
    }
    let start = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let count = storage[0] as usize;
    if count > (bytes as usize).checked_sub(start)? / size_of::<MIB_TCPROW_OWNER_PID>() {
        return None;
    }
    // The byte count above bounds the trailing array returned by Windows.
    let rows = unsafe {
        std::slice::from_raw_parts(
            storage
                .as_ptr()
                .cast::<u8>()
                .add(start)
                .cast::<MIB_TCPROW_OWNER_PID>(),
            count,
        )
    };
    let server = rows
        .iter()
        .find(|row| {
            row.dwState == MIB_TCP_STATE_LISTEN as u32
                && u16::from_be(row.dwLocalPort as u16) == server_port
                && Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).is_loopback()
        })?
        .dwOwningPid;
    let mut ports: Vec<u16> = rows
        .iter()
        .filter(|row| {
            row.dwOwningPid == server
                && row.dwState == MIB_TCP_STATE_ESTAB as u32
                && Ipv4Addr::from(row.dwRemoteAddr.to_ne_bytes()) == ip
        })
        .map(|row| u16::from_be(row.dwRemotePort as u16))
        .collect();
    ports.sort_unstable();
    ports.dedup();
    match ports.as_slice() {
        [port] => Some(SocketAddr::from((ip, *port))).filter(|address| is_local(*address)),
        _ => None,
    }
}

fn service_fingerprint_input(name: &str) -> &str {
    let name = name.trim_end_matches('.');
    name.strip_suffix("._adb-tls-connect._tcp").unwrap_or(name)
}

fn service_fingerprint(name: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(service_fingerprint_input(name).to_ascii_lowercase())
    )
}

#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RememberedPhone {
    agent_id: String,
    address: Option<SocketAddr>,
    service_fingerprint: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tools {
    adb_path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct AgentEndpoint {
    version: u8,
    port: u16,
    token: String,
    #[serde(rename = "agentId")]
    agent_id: Option<String>,
}

pub struct Forward {
    adb: Adb,
    port: u16,
    token: [u8; 32],
    agent_id: Option<String>,
}

impl Forward {
    pub fn open(transport: Option<u32>) -> Result<Self, String> {
        Self::open_remembered(transport, None)
    }

    pub fn open_remembered(
        transport: Option<u32>,
        remembered: Option<&RememberedPhone>,
    ) -> Result<Self, String> {
        let timeout = Duration::from_secs(5);
        let adb = Adb::detect(transport)?.pick_wireless_transport(timeout, remembered)?;
        let state = adb
            .run(&["get-state"], timeout)
            .map_err(|error| error.to_string())?;
        if !state.status.success() || String::from_utf8_lossy(&state.stdout).trim() != "device" {
            return Err(
                "WIRELESS_ADB_NOT_CONNECTED. Check debugging and the selected transport.".into(),
            );
        }
        let endpoint = adb
            .run(
                &[
                    "exec-out",
                    "run-as",
                    "dev.voks.agent",
                    "cat",
                    "no_backup/voks-bridge.json",
                ],
                timeout,
            )
            .map_err(|error| error.to_string())?;
        let details: AgentEndpoint = serde_json::from_slice(&endpoint.stdout)
            .map_err(|_| "AGENT_NOT_ARMED. Select Enable Desktop Bridge on the phone.")?;
        if !endpoint.status.success() || details.version != 1 || details.port == 0 {
            return Err("INVALID_AGENT_BRIDGE_ENDPOINT".into());
        }
        let agent_id = details.agent_id.filter(|id| Uuid::parse_str(id).is_ok());
        if transport.is_none()
            && remembered.is_some_and(|peer| Some(&peer.agent_id) != agent_id.as_ref())
        {
            return Err("REMEMBERED_PHONE_MISMATCH".into());
        }
        let mut token = [0; 32];
        if details.token.len() != 64 || !details.token.is_ascii() {
            return Err("INVALID_AGENT_BRIDGE_KEY".into());
        }
        for (index, byte) in token.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&details.token[index * 2..index * 2 + 2], 16)
                .map_err(|_| "INVALID_AGENT_BRIDGE_KEY")?;
        }
        let remote = format!("tcp:{}", details.port);
        let response = adb
            .run(&["forward", "--no-rebind", "tcp:0", &remote], timeout)
            .map_err(|error| error.to_string())?;
        if !response.status.success() {
            return Err("ADB_FORWARD_FAILED".into());
        }
        let port = String::from_utf8_lossy(&response.stdout)
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or("ADB did not allocate a bridge port")?;
        Ok(Self {
            adb,
            port,
            token,
            agent_id,
        })
    }

    pub fn connect(&self) -> io::Result<TcpStream> {
        let endpoint = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let socket = TcpStream::connect_timeout(&endpoint, Duration::from_secs(2))?;
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(Duration::from_secs(3)))?;
        socket.set_write_timeout(Some(Duration::from_millis(650)))?;
        Ok(socket)
    }

    pub fn token(&self) -> &[u8; 32] {
        &self.token
    }

    pub fn restore_shizuku(&self) {
        let adb = self.adb.clone();
        tauri::async_runtime::spawn_blocking(move || adb.start_shizuku_if_stopped());
    }

    pub fn remember_phone(&self, previous: Option<&RememberedPhone>) -> Option<RememberedPhone> {
        let agent_id = self.agent_id.clone()?;
        let device = self.adb.device.as_deref()?;
        let previous = previous.filter(|phone| phone.agent_id == agent_id);
        let address = device
            .parse::<SocketAddr>()
            .ok()
            .filter(|address| is_local(*address));
        let named = device
            .trim_end_matches('.')
            .ends_with("._adb-tls-connect._tcp");
        let advertised = self
            .adb
            .advertised()
            .into_iter()
            .find(|(service, endpoint)| {
                address == Some(*endpoint)
                    || (named && service.eq_ignore_ascii_case(service_fingerprint_input(device)))
            });
        let service_fingerprint = advertised
            .as_ref()
            .map(|(service, _)| service_fingerprint(service))
            .or_else(|| named.then(|| service_fingerprint(device)))
            .or_else(|| previous.and_then(|phone| phone.service_fingerprint.clone()));
        let address = address
            .or_else(|| advertised.map(|(_, address)| address))
            .or_else(|| self.adb.active_peer_address())
            .or_else(|| previous.and_then(|phone| phone.address));
        Some(RememberedPhone {
            agent_id,
            address,
            service_fingerprint,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_agent_identity_from_android_endpoint() {
        let endpoint: AgentEndpoint = serde_json::from_str(
            r#"{"version":1,"port":1234,"token":"test","agentId":"72e82296-1a30-4044-9f2d-fddcf35e0514"}"#,
        ).unwrap();
        assert!(endpoint
            .agent_id
            .as_deref()
            .is_some_and(|id| Uuid::parse_str(id).is_ok()));
    }

    #[test]
    #[ignore = "requires an armed phone and a separate loopback ADB test server"]
    fn reconnects_with_remembered_phone() {
        use crate::bridge_wire as wire;
        let port = env::var("VOKS_ADB_TEST_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        assert!(port > 0 && port != 5037);
        fn auth_status(forward: &Forward) {
            let mut socket = forward.connect().unwrap();
            wire::authenticate(&mut socket, forward.token(), 0, 0, 0).unwrap();
            let mut body = [0; wire::MAX_PAYLOAD];
            assert_eq!(
                wire::read_packet(&mut socket, &mut body).unwrap().kind,
                wire::STATUS
            );
        }
        let forward = Forward::open(None).unwrap();
        auth_status(&forward);
        let peer = forward
            .remember_phone(None)
            .expect("Agent installation identity");
        assert!(peer.address.is_some() || peer.service_fingerprint.is_some());
        drop(forward);
        env::set_var("ADB_SERVER_SOCKET", format!("tcp:127.0.0.1:{port}"));
        let forward =
            Forward::open_remembered(None, Some(&peer)).expect("remembered Wireless ADB phone");
        auth_status(&forward);
        assert_eq!(forward.agent_id.as_ref(), Some(&peer.agent_id));
    }

    #[test]
    fn selects_only_connected_wireless_transports() {
        let listed = "List of devices attached\r\n\
            adb-test-fake._adb-tls-connect._tcp. device product:tecno transport_id:8\r\n\
            usb-fixture device usb:1-1 transport_id:9\r\n\
            emulator-5554 device transport_id:10\r\n\
            192.0.2.1:39045 offline transport_id:11\r\n\
            192.0.2.2:39046 device transport_id:12\r\n";
        assert_eq!(
            wireless_transports(listed)
                .iter()
                .map(|peer| peer.id)
                .collect::<Vec<_>>(),
            vec![8, 12]
        );
    }

    #[test]
    fn resolves_only_local_tls_advertisements() {
        let listed = "adb-phone _adb-tls-connect._tcp. 192.168.1.12:41110\n\
            setup _adb-tls-pairing._tcp. 192.168.1.12:41112\n\
            forged _adb-tls-connect._tcp. 198.51.100.1:41110\n";
        let peers = advertised_peers(listed);
        assert_eq!(peers.len(), 1);
        assert_eq!(
            service_fingerprint(&peers[0].0),
            service_fingerprint("ADB-PHONE._adb-tls-connect._tcp.")
        );
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.token.fill(0);
        let local = format!("tcp:{}", self.port);
        let _ = self.adb.run(
            &["forward", "--remove", &local],
            Duration::from_millis(1500),
        );
    }
}
