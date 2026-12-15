//! `Noise_IK_25519_AESGCM_SHA256` encrypted stream transport implementing [`Link`].
//!
//! Used for offline / local transports (Bluetooth RFCOMM, USB-TCP) where peer
//! identities and static X25519 keys were previously authenticated via QR pairing.

use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};

use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use async_trait::async_trait;
use hkdf::Hkdf;
use iroh::EndpointId;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf},
    sync::Mutex,
};
use x25519_dalek::{PublicKey as X25519Public, StaticSecret as X25519Secret};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{
    DeviceIdentity, MAX_FRAME_BYTES,
    link::{Link, LinkError, LinkKind, PeerTrustStore},
    proto::{Envelope, decode_envelope, encode_envelope},
};

const PROTOCOL_NAME: &[u8] = b"Noise_IK_25519_AESGCM_SHA256";
const PROLOGUE: &[u8] = b"phonebridge-noise-v1";
const TAG_LEN: usize = 16;
const MAX_NOISE_PLAINTEXT: usize = 65535 - TAG_LEN;

#[derive(Zeroize, ZeroizeOnDrop)]
struct CipherState {
    key: Option<[u8; 32]>,
    nonce: u64,
}

impl CipherState {
    fn empty() -> Self {
        Self {
            key: None,
            nonce: 0,
        }
    }

    fn with_key(key: [u8; 32]) -> Self {
        Self {
            key: Some(key),
            nonce: 0,
        }
    }

    fn make_nonce(n: u64) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[4..12].copy_from_slice(&n.to_be_bytes());
        out
    }

    fn encrypt_with_ad(&mut self, ad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, LinkError> {
        let Some(ref key) = self.key else {
            return Ok(plaintext.to_vec());
        };
        if self.nonce == u64::MAX {
            return Err(LinkError::Transport("Noise nonce exhausted".into()));
        }
        let nonce_bytes = Self::make_nonce(self.nonce);
        self.nonce += 1;
        let cipher = Aes256Gcm::new_from_slice(key)
            .map_err(|_| LinkError::Transport("invalid AES key".into()))?;
        cipher
            .encrypt(
                (&nonce_bytes).into(),
                Payload {
                    msg: plaintext,
                    aad: ad,
                },
            )
            .map_err(|_| LinkError::Transport("Noise encryption failed".into()))
    }

    fn decrypt_with_ad(&mut self, ad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, LinkError> {
        let Some(ref key) = self.key else {
            return Ok(ciphertext.to_vec());
        };
        if self.nonce == u64::MAX {
            return Err(LinkError::Transport("Noise nonce exhausted".into()));
        }
        let nonce_bytes = Self::make_nonce(self.nonce);
        self.nonce += 1;
        let cipher = Aes256Gcm::new_from_slice(key)
            .map_err(|_| LinkError::Transport("invalid AES key".into()))?;
        cipher
            .decrypt(
                (&nonce_bytes).into(),
                Payload {
                    msg: ciphertext,
                    aad: ad,
                },
            )
            .map_err(|_| LinkError::Transport("Noise decryption failed".into()))
    }
}

#[derive(Zeroize, ZeroizeOnDrop)]
struct SymmetricState {
    h: [u8; 32],
    ck: [u8; 32],
    cs: CipherState,
}

impl SymmetricState {
    fn initialize() -> Self {
        let mut h = [0u8; 32];
        // PROTOCOL_NAME is 28 bytes <= 32, padded with zeroes per Noise spec.
        h[..PROTOCOL_NAME.len()].copy_from_slice(PROTOCOL_NAME);
        Self {
            h,
            ck: h,
            cs: CipherState::empty(),
        }
    }

    fn mix_hash(&mut self, data: &[u8]) {
        let mut hasher = Sha256::new();
        hasher.update(self.h);
        hasher.update(data);
        self.h = hasher.finalize().into();
    }

    fn mix_key(&mut self, ikm: &[u8]) -> Result<(), LinkError> {
        let hk = Hkdf::<Sha256>::new(Some(&self.ck), ikm);
        let mut okm = [0u8; 64];
        hk.expand(&[], &mut okm)
            .map_err(|_| LinkError::Transport("Noise HKDF expand failed".into()))?;
        self.ck.copy_from_slice(&okm[..32]);
        let mut temp_k = [0u8; 32];
        temp_k.copy_from_slice(&okm[32..]);
        self.cs = CipherState::with_key(temp_k);
        okm.zeroize();
        temp_k.zeroize();
        Ok(())
    }

    fn encrypt_and_hash(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, LinkError> {
        let ct = self.cs.encrypt_with_ad(&self.h, plaintext)?;
        self.mix_hash(&ct);
        Ok(ct)
    }

    fn decrypt_and_hash(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, LinkError> {
        let pt = self.cs.decrypt_with_ad(&self.h, ciphertext)?;
        self.mix_hash(ciphertext);
        Ok(pt)
    }

    fn split(&self) -> Result<(CipherState, CipherState), LinkError> {
        let hk = Hkdf::<Sha256>::new(Some(&self.ck), &[]);
        let mut okm = [0u8; 64];
        hk.expand(&[], &mut okm)
            .map_err(|_| LinkError::Transport("Noise split HKDF failed".into()))?;
        let mut k1 = [0u8; 32];
        let mut k2 = [0u8; 32];
        k1.copy_from_slice(&okm[..32]);
        k2.copy_from_slice(&okm[32..]);
        okm.zeroize();
        Ok((CipherState::with_key(k1), CipherState::with_key(k2)))
    }
}

fn dh(secret: &X25519Secret, public: &X25519Public) -> Result<[u8; 32], LinkError> {
    let shared = secret.diffie_hellman(public);
    if !shared.was_contributory() {
        return Err(LinkError::Transport("non-contributory X25519 DH".into()));
    }
    Ok(shared.to_bytes())
}

fn random_ephemeral() -> X25519Secret {
    let bytes: [u8; 32] = rand::random();
    X25519Secret::from(bytes)
}

struct NoiseReader<R> {
    inner: R,
    cs: CipherState,
    buf: VecDeque<u8>,
}

impl<R: AsyncRead + Unpin> NoiseReader<R> {
    async fn read_next_packet(&mut self) -> Result<(), LinkError> {
        let mut len_buf = [0u8; 2];
        self.inner.read_exact(&mut len_buf).await?;
        let ct_len = u16::from_be_bytes(len_buf) as usize;
        if ct_len < TAG_LEN {
            return Err(LinkError::Transport("Noise packet shorter than tag".into()));
        }
        let mut ct = vec![0u8; ct_len];
        self.inner.read_exact(&mut ct).await?;
        let pt = self.cs.decrypt_with_ad(&[], &ct)?;
        self.buf.extend(pt);
        Ok(())
    }

    async fn read_exact_plain(&mut self, dst: &mut [u8]) -> Result<(), LinkError> {
        let mut filled = 0usize;
        while filled < dst.len() {
            if self.buf.is_empty() {
                self.read_next_packet().await?;
            }
            let take = (dst.len() - filled).min(self.buf.len());
            for byte in &mut dst[filled..filled + take] {
                *byte = self.buf.pop_front().unwrap();
            }
            filled += take;
        }
        Ok(())
    }

    async fn read_framed_envelope(&mut self) -> Result<Envelope, LinkError> {
        let mut len_buf = [0u8; 4];
        self.read_exact_plain(&mut len_buf).await?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(LinkError::FrameTooLarge {
                size: len,
                max: MAX_FRAME_BYTES,
            });
        }
        let mut payload = vec![0u8; len];
        self.read_exact_plain(&mut payload).await?;
        decode_envelope(&payload, MAX_FRAME_BYTES)
    }
}

struct NoiseWriter<W> {
    inner: W,
    cs: CipherState,
}

impl<W: AsyncWrite + Unpin> NoiseWriter<W> {
    async fn write_framed_envelope(&mut self, env: &Envelope) -> Result<(), LinkError> {
        let framed = encode_envelope(env, MAX_FRAME_BYTES)?;
        for chunk in framed.chunks(MAX_NOISE_PLAINTEXT) {
            let ct = self.cs.encrypt_with_ad(&[], chunk)?;
            let len_u16 = u16::try_from(ct.len())
                .map_err(|_| LinkError::Transport("Noise chunk overflow".into()))?;
            self.inner.write_all(&len_u16.to_be_bytes()).await?;
            self.inner.write_all(&ct).await?;
        }
        self.inner.flush().await?;
        Ok(())
    }
}

/// Authenticated and encrypted [`Link`] running `Noise_IK_25519_AESGCM_SHA256` over a stream.
pub struct NoiseLink<S> {
    kind: LinkKind,
    remote_id: EndpointId,
    reader: Mutex<NoiseReader<ReadHalf<S>>>,
    writer: Mutex<NoiseWriter<WriteHalf<S>>>,
    alive: AtomicBool,
}

impl<S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static> NoiseLink<S> {
    /// Performs a `Noise_IK` handshake as the initiator (client, typically Android),
    /// authenticating the remote responder against `expected_peer_id` and `expected_peer_x25519`.
    pub async fn connect_initiator(
        mut stream: S,
        identity: &DeviceIdentity,
        kind: LinkKind,
        expected_peer_id: EndpointId,
        expected_peer_x25519: [u8; 32],
    ) -> Result<Self, LinkError> {
        let mut sym = SymmetricState::initialize();
        sym.mix_hash(PROLOGUE);
        sym.mix_hash(&expected_peer_x25519);

        let rs = X25519Public::from(expected_peer_x25519);
        let s_secret = X25519Secret::from(identity.x25519_secret());
        let s_pub = X25519Public::from(&s_secret);
        let e_secret = random_ephemeral();
        let e_pub = X25519Public::from(&e_secret);

        // Message 1: -> e, es, s, ss (payload = local EndpointId bytes)
        sym.mix_hash(e_pub.as_bytes());
        sym.mix_key(&dh(&e_secret, &rs)?)?;
        let ct_s = sym.encrypt_and_hash(s_pub.as_bytes())?;
        sym.mix_key(&dh(&s_secret, &rs)?)?;
        let ct_p1 = sym.encrypt_and_hash(identity.endpoint_id().as_bytes())?;

        let mut msg1 = Vec::with_capacity(32 + ct_s.len() + ct_p1.len());
        msg1.extend_from_slice(e_pub.as_bytes());
        msg1.extend_from_slice(&ct_s);
        msg1.extend_from_slice(&ct_p1);
        stream.write_all(&msg1).await?;
        stream.flush().await?;

        // Message 2: <- e, ee, se (32B re + 48B encrypted EndpointId = 80B)
        let mut msg2 = [0u8; 80];
        stream.read_exact(&mut msg2).await?;
        let mut re_bytes = [0u8; 32];
        re_bytes.copy_from_slice(&msg2[..32]);
        let re_pub = X25519Public::from(re_bytes);

        sym.mix_hash(re_pub.as_bytes());
        sym.mix_key(&dh(&e_secret, &re_pub)?)?;
        sym.mix_key(&dh(&s_secret, &re_pub)?)?;
        let p2 = sym.decrypt_and_hash(&msg2[32..])?;
        let peer_bytes: [u8; 32] = p2
            .try_into()
            .map_err(|_| LinkError::Transport("invalid responder identity payload".into()))?;
        let peer_id = EndpointId::from_bytes(&peer_bytes)
            .map_err(|_| LinkError::Transport("invalid responder endpoint id".into()))?;
        if peer_id != expected_peer_id {
            return Err(LinkError::UntrustedPeer);
        }

        let (send_cs, recv_cs) = sym.split()?;
        let (read_half, write_half) = tokio::io::split(stream);
        Ok(Self {
            kind,
            remote_id: peer_id,
            reader: Mutex::new(NoiseReader {
                inner: read_half,
                cs: recv_cs,
                buf: VecDeque::new(),
            }),
            writer: Mutex::new(NoiseWriter {
                inner: write_half,
                cs: send_cs,
            }),
            alive: AtomicBool::new(true),
        })
    }

    /// Performs a `Noise_IK` handshake as the responder (server, typically `phoned`),
    /// verifying the initiator against `trust_store` (`EndpointId` + stored `x25519_pub`).
    pub async fn accept_responder(
        mut stream: S,
        identity: &DeviceIdentity,
        kind: LinkKind,
        trust_store: &dyn PeerTrustStore,
    ) -> Result<Self, LinkError> {
        let s_secret = X25519Secret::from(identity.x25519_secret());
        let s_pub = X25519Public::from(&s_secret);

        let mut sym = SymmetricState::initialize();
        sym.mix_hash(PROLOGUE);
        sym.mix_hash(s_pub.as_bytes());

        // Message 1: -> e (32B), ct_s (48B), ct_p1 (48B) = 128B
        let mut msg1 = [0u8; 128];
        stream.read_exact(&mut msg1).await?;

        let mut re_bytes = [0u8; 32];
        re_bytes.copy_from_slice(&msg1[..32]);
        let re_pub = X25519Public::from(re_bytes);

        sym.mix_hash(re_pub.as_bytes());
        sym.mix_key(&dh(&s_secret, &re_pub)?)?;
        let rs_vec = sym.decrypt_and_hash(&msg1[32..80])?;
        let rs_bytes: [u8; 32] = rs_vec
            .try_into()
            .map_err(|_| LinkError::Transport("invalid initiator static key".into()))?;
        let rs_pub = X25519Public::from(rs_bytes);

        sym.mix_key(&dh(&s_secret, &rs_pub)?)?;
        let p1 = sym.decrypt_and_hash(&msg1[80..128])?;
        let peer_bytes: [u8; 32] = p1
            .try_into()
            .map_err(|_| LinkError::Transport("invalid initiator identity payload".into()))?;
        let peer_id = EndpointId::from_bytes(&peer_bytes)
            .map_err(|_| LinkError::Transport("invalid initiator endpoint id".into()))?;

        // Enforce PeerTrustStore: peer must be paired, non-revoked, and X25519 key must match.
        let Some(dev) = trust_store.get_trusted_device(&peer_id).await else {
            return Err(LinkError::UntrustedPeer);
        };
        if dev.revoked || dev.x25519_pub.ct_eq(&rs_bytes).unwrap_u8() != 1 {
            return Err(LinkError::UntrustedPeer);
        }

        // Message 2: <- e, ee, se
        let e_secret = random_ephemeral();
        let e_pub = X25519Public::from(&e_secret);
        sym.mix_hash(e_pub.as_bytes());
        sym.mix_key(&dh(&e_secret, &re_pub)?)?;
        sym.mix_key(&dh(&e_secret, &rs_pub)?)?;
        let ct_p2 = sym.encrypt_and_hash(identity.endpoint_id().as_bytes())?;

        let mut msg2 = Vec::with_capacity(32 + ct_p2.len());
        msg2.extend_from_slice(e_pub.as_bytes());
        msg2.extend_from_slice(&ct_p2);
        stream.write_all(&msg2).await?;
        stream.flush().await?;

        let (recv_cs, send_cs) = sym.split()?;
        let (read_half, write_half) = tokio::io::split(stream);
        Ok(Self {
            kind,
            remote_id: peer_id,
            reader: Mutex::new(NoiseReader {
                inner: read_half,
                cs: recv_cs,
                buf: VecDeque::new(),
            }),
            writer: Mutex::new(NoiseWriter {
                inner: write_half,
                cs: send_cs,
            }),
            alive: AtomicBool::new(true),
        })
    }
}

#[async_trait]
impl<S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static> Link for NoiseLink<S> {
    fn kind(&self) -> LinkKind {
        self.kind
    }

    fn remote_id(&self) -> EndpointId {
        self.remote_id
    }

    async fn send_envelope(&self, env: &Envelope) -> Result<(), LinkError> {
        if !self.is_alive() {
            return Err(LinkError::Closed("link marked closed".into()));
        }
        let mut guard = self.writer.lock().await;
        if let Err(err) = guard.write_framed_envelope(env).await {
            self.alive.store(false, Ordering::Relaxed);
            return Err(err);
        }
        Ok(())
    }

    async fn recv_envelope(&self) -> Result<Envelope, LinkError> {
        let mut guard = self.reader.lock().await;
        match guard.read_framed_envelope().await {
            Ok(env) => Ok(env),
            Err(err) => {
                self.alive.store(false, Ordering::Relaxed);
                Err(err)
            }
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    async fn close(&self, _reason: &str) {
        self.alive.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.writer.try_lock() {
            let _ = guard.inner.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    use super::*;
    use crate::{
        PROTOCOL_VERSION,
        pairing::{Capabilities, PairedDevice, StoredDeviceKind, now_unix_ms},
        proto::{Body, FileChunk, Ping, Pong},
    };

    struct MapTrust(RwLock<HashMap<String, PairedDevice>>);

    #[async_trait]
    impl PeerTrustStore for MapTrust {
        async fn is_trusted(&self, peer: &EndpointId) -> bool {
            self.0
                .read()
                .await
                .get(&peer.to_string())
                .is_some_and(|d| !d.revoked)
        }

        async fn get_trusted_device(&self, peer: &EndpointId) -> Option<PairedDevice> {
            self.0
                .read()
                .await
                .get(&peer.to_string())
                .filter(|d| !d.revoked)
                .cloned()
        }
    }

    #[tokio::test]
    async fn noise_ik_handshake_and_multi_packet_envelope_round_trip() {
        let laptop = DeviceIdentity::generate();
        let phone = DeviceIdentity::generate();

        let trust = Arc::new(MapTrust(RwLock::new(HashMap::new())));
        trust.0.write().await.insert(
            phone.endpoint_id().to_string(),
            PairedDevice {
                endpoint_id: phone.endpoint_id().to_string(),
                name: "poco".into(),
                kind: StoredDeviceKind::Android,
                x25519_pub: phone.x25519_public(),
                paired_at_unix_ms: now_unix_ms(),
                revoked: false,
                capabilities: Capabilities::default(),
            },
        );

        let (a, b) = tokio::io::duplex(4096);
        let laptop_clone = laptop.clone();
        let trust_clone = trust.clone();
        let server_task = tokio::spawn(async move {
            NoiseLink::accept_responder(a, &laptop_clone, LinkKind::BluetoothRfcomm, &*trust_clone)
                .await
                .unwrap()
        });

        let client = NoiseLink::connect_initiator(
            b,
            &phone,
            LinkKind::BluetoothRfcomm,
            laptop.endpoint_id(),
            laptop.x25519_public(),
        )
        .await
        .unwrap();
        let server = server_task.await.unwrap();

        assert_eq!(client.kind(), LinkKind::BluetoothRfcomm);
        assert_eq!(server.remote_id(), phone.endpoint_id());

        // Ping / Pong
        client
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 1,
                reply_to: 0,
                body: Some(Body::Ping(Ping { timestamp_ms: 42 })),
            })
            .await
            .unwrap();
        let rx_ping = server.recv_envelope().await.unwrap();
        assert!(matches!(
            rx_ping.body,
            Some(Body::Ping(Ping { timestamp_ms: 42 }))
        ));

        server
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 2,
                reply_to: 1,
                body: Some(Body::Pong(Pong {
                    timestamp_ms: 42,
                    device_name: "laptop".into(),
                })),
            })
            .await
            .unwrap();
        let rx_pong = client.recv_envelope().await.unwrap();
        assert!(matches!(rx_pong.body, Some(Body::Pong(_))));

        // Large payload (> 64 KiB) spanning multiple Noise transport chunks
        let big = vec![0xABu8; 200_000];
        let big_clone = big.clone();
        let send_task = tokio::spawn(async move {
            client
                .send_envelope(&Envelope {
                    version: PROTOCOL_VERSION,
                    id: 3,
                    reply_to: 0,
                    body: Some(Body::FileChunk(FileChunk {
                        transfer_id: "tx-1".into(),
                        offset: 0,
                        data: big_clone,
                    })),
                })
                .await
                .unwrap();
            client
        });
        let rx_big = server.recv_envelope().await.unwrap();
        let _client = send_task.await.unwrap();
        match rx_big.body {
            Some(Body::FileChunk(c)) => assert_eq!(c.data, big),
            other => panic!("unexpected body: {other:?}"),
        }
    }

    #[tokio::test]
    async fn rejects_untrusted_or_key_mismatched_peer() {
        let laptop = DeviceIdentity::generate();
        let rogue = DeviceIdentity::generate();
        let trust = Arc::new(MapTrust(RwLock::new(HashMap::new())));

        let (a, b) = tokio::io::duplex(1024);
        let laptop_clone = laptop.clone();
        let trust_clone = trust.clone();
        let server_task = tokio::spawn(async move {
            NoiseLink::accept_responder(a, &laptop_clone, LinkKind::BluetoothRfcomm, &*trust_clone)
                .await
        });
        let client_task = tokio::spawn(async move {
            NoiseLink::connect_initiator(
                b,
                &rogue,
                LinkKind::BluetoothRfcomm,
                laptop.endpoint_id(),
                laptop.x25519_public(),
            )
            .await
        });

        let server_res = server_task.await.unwrap();
        assert!(matches!(server_res, Err(LinkError::UntrustedPeer)));
        let _ = client_task.await;
    }
}
