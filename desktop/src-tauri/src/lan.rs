use crate::lan_identity::{hex, pairing_code, Identity, PhonePeer};
use crate::lan_transport::LanSocket;
use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use uuid::Uuid;

const SERVICE: &str = "_voks._tcp.local.";

#[derive(Clone, Serialize)]
pub struct DiscoveredPhone {
    name: String,
    address: SocketAddr,
    id: String,
}

struct Discovery {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    phones: BTreeMap<String, Vec<DiscoveredPhone>>,
}

impl Discovery {
    fn start() -> Option<Self> {
        let daemon = ServiceDaemon::new().ok()?;
        let events = daemon.browse(SERVICE).ok()?;
        Some(Self {
            daemon,
            events,
            phones: BTreeMap::new(),
        })
    }

    fn candidates(&mut self) -> Vec<DiscoveredPhone> {
        for event in self.events.try_iter() {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    let Some(id) = info.get_property_val_str("id") else {
                        continue;
                    };
                    if id.len() != 32
                        || !id.bytes().all(|item| item.is_ascii_hexdigit())
                        || info.get_property_val_str("v") != Some("3")
                    {
                        continue;
                    }
                    let endpoints = info
                        .get_addresses_v4()
                        .into_iter()
                        .map(|ip| SocketAddr::from((ip, info.get_port())))
                        .filter(|address| private_endpoint(*address))
                        .map(|address| DiscoveredPhone {
                            name: format!("VOKS {}", &id[..8]),
                            address,
                            id: id.into(),
                        })
                        .collect();
                    self.phones.insert(info.get_fullname().into(), endpoints);
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    self.phones.remove(&name);
                }
                _ => {}
            }
        }
        self.phones.values().flatten().take(24).cloned().collect()
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

fn private_endpoint(address: SocketAddr) -> bool {
    address.port() != 0
        && match address.ip() {
            std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
            std::net::IpAddr::V6(ip) => ip.is_unique_local(),
        }
}

#[derive(Clone, Default, Serialize)]
struct PairView {
    phase: &'static str,
    code: Option<String>,
    error: Option<String>,
}

#[derive(Default)]
struct PairState {
    view: PairView,
    decision: Option<bool>,
}

#[derive(Serialize)]
pub struct NetworkView {
    paired: bool,
    mdns: bool,
    phones: Vec<DiscoveredPhone>,
    pair: PairView,
    error: Option<String>,
}

pub struct LanManager {
    identity: Option<Identity>,
    error: Option<String>,
    discovery: Mutex<Option<Discovery>>,
    pair: Mutex<PairState>,
    decision: Condvar,
}

impl LanManager {
    pub fn new(directory: &Path) -> Self {
        let (identity, error) = match Identity::load(directory.join("lan-identity.dpapi")) {
            Ok(identity) => (Some(identity), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            identity,
            error,
            discovery: Mutex::new(Discovery::start()),
            pair: Mutex::new(PairState::default()),
            decision: Condvar::new(),
        }
    }

    pub fn identity(&self) -> Result<&Identity, String> {
        self.identity.as_ref().ok_or_else(|| {
            self.error
                .clone()
                .unwrap_or_else(|| "LAN_STORE_UNAVAILABLE".into())
        })
    }
    pub fn peer(&self) -> Option<PhonePeer> {
        self.identity.as_ref()?.peer()
    }

    pub fn candidates(&self, peer: PhonePeer) -> Vec<SocketAddr> {
        let id = hex(&peer.pin[..16]);
        let mut addrs = self
            .discovery
            .lock()
            .ok()
            .and_then(|mut source| source.as_mut().map(Discovery::candidates))
            .unwrap_or_default()
            .into_iter()
            .filter(|phone| phone.id.eq_ignore_ascii_case(&id))
            .map(|phone| phone.address)
            .collect::<Vec<_>>();
        if !addrs.contains(&peer.address) {
            addrs.push(peer.address);
        }
        addrs.truncate(4);
        addrs
    }

    pub fn view(&self) -> NetworkView {
        let mut discovery = self.discovery.lock().expect("discovery lock");
        let mdns = discovery.is_some();
        let phones = discovery
            .as_mut()
            .map(Discovery::candidates)
            .unwrap_or_default();
        NetworkView {
            paired: self.peer().is_some(),
            mdns,
            phones,
            pair: self.pair.lock().expect("pair lock").view.clone(),
            error: self.error.clone(),
        }
    }

    pub fn pair(self: &Arc<Self>, address: String) -> Result<(), String> {
        let address = parse_address(&address)?;
        let mut state = self.pair.lock().map_err(|_| "LAN_PAIR_BUSY")?;
        self.identity()?;
        if self.peer().is_some() {
            return Err("LAN_PAIR_ALREADY_TRUSTED".into());
        }
        if matches!(state.view.phase, "CONNECTING" | "CONFIRM" | "WAIT_PHONE") {
            return Err("LAN_PAIR_BUSY".into());
        }
        *state = PairState {
            view: PairView {
                phase: "CONNECTING",
                ..PairView::default()
            },
            ..PairState::default()
        };
        drop(state);
        let pending = Arc::clone(self);
        tauri::async_runtime::spawn_blocking(move || {
            let result = pending.exchange(address);
            if let Ok(mut state) = pending.pair.lock() {
                state.view = PairView {
                    phase: if result.is_ok() { "PAIRED" } else { "ERROR" },
                    code: None,
                    error: result.err(),
                };
            }
        });
        Ok(())
    }

    fn exchange(&self, address: SocketAddr) -> Result<(), String> {
        let identity = self.identity()?;
        let mut socket = LanSocket::connect(address, identity.client(None)?).map_err(|error| {
            if error == "LAN_TLS_REJECTED" {
                "LAN_PAIR_TLS_FAILED".into()
            } else {
                error
            }
        })?;
        let nonce = Uuid::new_v4().into_bytes();
        socket
            .write_all(b"VOKSPR03")
            .and_then(|_| socket.write_all(&nonce))
            .and_then(|_| socket.flush())
            .map_err(|_| "LAN_PAIR_FAILED")?;
        let mut reply = [0; 16];
        socket
            .read_exact(&mut reply)
            .map_err(|_| "LAN_PAIR_UNAVAILABLE")?;
        let code = pairing_code(socket.peer, identity.own_pin(), &nonce, &reply);
        {
            let mut pair = self.pair.lock().map_err(|_| "LAN_PAIR_BUSY")?;
            pair.view = PairView {
                phase: "CONFIRM",
                code: Some(code),
                error: None,
            };
            let (mut pair, _) = self
                .decision
                .wait_timeout_while(pair, Duration::from_secs(80), |pair| {
                    pair.decision.is_none()
                })
                .map_err(|_| "LAN_PAIR_FAILED")?;
            if pair.decision != Some(true) {
                return Err("LAN_PAIR_CANCELLED".into());
            }
            pair.view.phase = "WAIT_PHONE";
        }
        socket
            .write_all(&[1])
            .and_then(|_| socket.flush())
            .map_err(|_| "LAN_PAIR_FAILED")?;
        socket.set_read_timeout(Duration::from_secs(90));
        let mut accepted = [0];
        socket
            .read_exact(&mut accepted)
            .map_err(|_| "LAN_PAIR_UNAVAILABLE")?;
        if accepted != [1] {
            return Err("LAN_PAIR_CANCELLED".into());
        }
        identity.set_peer(Some(PhonePeer {
            pin: socket.peer,
            address,
        }))
    }

    pub fn confirm(&self, allow: bool) {
        if let Ok(mut state) = self.pair.lock() {
            if state.view.phase == "CONFIRM" || !allow && state.view.phase == "CONNECTING" {
                state.decision = Some(allow);
                self.decision.notify_all();
            }
        }
    }

    pub fn forget(&self) -> Result<(), String> {
        self.identity()?.set_peer(None)
    }

    pub fn set_address(&self, address: String) -> Result<(), String> {
        let mut peer = self.peer().ok_or("LAN_PAIR_REQUIRED")?;
        peer.address = parse_address(&address)?;
        self.identity()?.set_peer(Some(peer))
    }
}

fn parse_address(address: &str) -> Result<SocketAddr, String> {
    address
        .trim()
        .parse::<SocketAddr>()
        .ok()
        .filter(|endpoint| private_endpoint(*endpoint))
        .ok_or_else(|| "LAN_ADDRESS_INVALID".into())
}
