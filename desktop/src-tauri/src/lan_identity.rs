use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type Pin = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct PhonePeer {
    pub pin: Pin,
    pub address: SocketAddr,
}

#[derive(Deserialize, Serialize)]
struct Saved {
    cert: Vec<u8>,
    private_key: Vec<u8>,
    peer: Option<PhonePeer>,
}

pub struct Identity {
    path: PathBuf,
    data: Mutex<Saved>,
}

impl Identity {
    pub fn load(path: PathBuf) -> Result<Self, String> {
        let saved = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&dpapi(&bytes, false)?).map_err(|_| "LAN_STORE_INVALID")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let generated = rcgen::generate_simple_self_signed(vec!["voks.local".into()])
                    .map_err(|_| "LAN_IDENTITY_FAILED")?;
                let record = Saved {
                    cert: generated.cert.der().to_vec(),
                    private_key: generated.signing_key.serialize_der(),
                    peer: None,
                };
                save(&path, &record)?;
                record
            }
            Err(_) => return Err("LAN_STORE_UNAVAILABLE".into()),
        };
        Ok(Self {
            path,
            data: Mutex::new(saved),
        })
    }

    pub fn peer(&self) -> Option<PhonePeer> {
        self.data.lock().ok()?.peer
    }

    pub fn own_pin(&self) -> Pin {
        pin(&self.data.lock().expect("LAN identity lock").cert)
    }

    pub fn set_peer(&self, peer: Option<PhonePeer>) -> Result<(), String> {
        let mut state = self.data.lock().map_err(|_| "LAN_STORE_UNAVAILABLE")?;
        let previous = state.peer;
        if previous == peer {
            return Ok(());
        }
        state.peer = peer;
        if let Err(error) = save(&self.path, &state) {
            state.peer = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn client(&self, expected: Option<Pin>) -> Result<Arc<ClientConfig>, String> {
        let state = self.data.lock().map_err(|_| "LAN_STORE_UNAVAILABLE")?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| "LAN_TLS_CONFIG")?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Verifier { expected, provider }))
            .with_client_auth_cert(
                vec![CertificateDer::from(state.cert.clone())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(state.private_key.clone())),
            )
            .map_err(|_| "LAN_TLS_CONFIG")?;
        config.resumption = rustls::client::Resumption::disabled();
        Ok(Arc::new(config))
    }
}

pub fn pin(der: &[u8]) -> Pin {
    Sha256::digest(der).into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn pairing_code(
    server: Pin,
    desktop: Pin,
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"VOKS LAN pairing v1\n");
    digest.update(hex(&server));
    digest.update(hex(&desktop));
    digest.update(client_nonce);
    digest.update(server_nonce);
    let uppercase = hex(&digest.finalize()[..16]).to_ascii_uppercase();
    (0..32)
        .step_by(4)
        .map(|pos| &uppercase[pos..pos + 4])
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug)]
struct Verifier {
    expected: Option<Pin>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if cert.is_empty() || cert.len() > 4096 || !intermediates.is_empty() {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        if self
            .expected
            .is_some_and(|expected| pin(cert.as_ref()) != expected)
        {
            return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
        }
        // Pairing defers authorization to comparison of both TLS certificate pins and fresh nonces.
        // rustls still validates CertificateVerify against this certificate below.
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn save(path: &Path, state: &Saved) -> Result<(), String> {
    let bytes = serde_json::to_vec(state).map_err(|_| "LAN_STORE_INVALID")?;
    let protected = dpapi(&bytes, true)?;
    let directory = path.parent().ok_or("LAN_STORE_UNAVAILABLE")?;
    std::fs::create_dir_all(directory).map_err(|_| "LAN_STORE_UNAVAILABLE")?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, protected).map_err(|_| "LAN_STORE_UNAVAILABLE")?;
    std::fs::rename(temp, path).map_err(|_| "LAN_STORE_UNAVAILABLE".into())
}

fn dpapi(bytes: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use std::{ptr, slice};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| "LAN_STORE_INVALID")?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    // DPAPI reads the input blob and owns the returned allocation until LocalFree.
    unsafe {
        let success = if protect {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if success == 0 || output.pbData.is_null() {
            return Err("LAN_DPAPI_FAILED".into());
        }
        let value = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        if !protect {
            ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        }
        LocalFree(output.pbData.cast());
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Identity {
        let generated = rcgen::generate_simple_self_signed(vec!["voks.local".into()]).unwrap();
        Identity {
            path: PathBuf::new(),
            data: Mutex::new(Saved {
                cert: generated.cert.der().to_vec(),
                private_key: generated.signing_key.serialize_der(),
                peer: None,
            }),
        }
    }

    #[test]
    fn matches_android_pairing_code() {
        let first = std::array::from_fn(|index| index as u8);
        let second = std::array::from_fn(|index| (index + 16) as u8);
        assert_eq!(
            pairing_code([0x11; 32], [0x22; 32], &first, &second),
            "8BDF 444F F50D 6B41 E0D7 1608 C232 8597"
        );
        assert_ne!(
            pairing_code([0x11; 32], [0x22; 32], &second, &first),
            "8BDF 444F F50D 6B41 E0D7 1608 C232 8597"
        );
    }

    #[test]
    fn tls_requires_the_desktop_certificate_and_matching_server_pin() {
        use crate::lan_transport::LanSocket;
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let client = identity();
        let unknown = identity();
        let server = identity();
        let server_pin = server.own_pin();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from(
                client.data.lock().unwrap().cert.clone(),
            ))
            .unwrap();
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider.clone(),
        )
        .build()
        .unwrap();
        let server_data = server.data.lock().unwrap();
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_client_cert_verifier(verifier)
            .with_single_cert(
                vec![CertificateDer::from(server_data.cert.clone())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server_data.private_key.clone())),
            )
            .unwrap();
        let config = Arc::new(config);
        for (credentials, expected, accepted) in [
            (&client, server_pin, true),
            (&client, [0; 32], false),
            (&unknown, server_pin, false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let config = config.clone();
            let server = std::thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                let mut stream = rustls::StreamOwned::new(
                    rustls::ServerConnection::new(config).unwrap(),
                    socket,
                );
                let mut request = [0; 4];
                stream.read_exact(&mut request).is_ok()
                    && request == *b"ping"
                    && stream.write_all(b"pong").is_ok()
            });
            let success = LanSocket::connect(address, credentials.client(Some(expected)).unwrap())
                .ok()
                .is_some_and(|mut socket| {
                    let mut response = [0; 4];
                    socket
                        .write_all(b"ping")
                        .and_then(|_| socket.flush())
                        .and_then(|_| socket.read_exact(&mut response))
                        .is_ok()
                        && response == *b"pong"
                });
            assert_eq!(success, accepted);
            assert_eq!(server.join().unwrap(), accepted);
        }
    }

    #[test]
    fn dpapi_round_trip_and_tamper() {
        let bytes = b"sample key payload";
        let mut encrypted = dpapi(bytes, true).unwrap();
        assert_ne!(&encrypted, bytes);
        assert_eq!(dpapi(&encrypted, false).unwrap(), bytes);
        let changed = encrypted.len() / 2;
        encrypted[changed] ^= 0x80;
        assert!(dpapi(&encrypted, false).is_err());
    }

    #[test]
    fn trusted_phone_survives_reloading_the_desktop_identity() {
        let path =
            std::env::temp_dir().join(format!("voks-identity-{}.dpapi", uuid::Uuid::new_v4()));
        let own_pin = {
            let identity = Identity::load(path.clone()).unwrap();
            identity
                .set_peer(Some(PhonePeer {
                    pin: [0x11; 32],
                    address: "192.168.10.2:54725".parse().unwrap(),
                }))
                .unwrap();
            identity.own_pin()
        };
        let reloaded = Identity::load(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(reloaded.own_pin(), own_pin);
        assert!(reloaded
            .peer()
            .is_some_and(|peer| peer.pin == [0x11; 32] && peer.address.port() == 54725));
    }
}
