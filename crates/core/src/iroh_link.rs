//! `iroh 1.7.0` transport implementation of [`Link`] with trust enforcement and QR pairing.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use iroh::{
    Endpoint, EndpointId,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use tokio::sync::Mutex;

use crate::{
    DeviceIdentity, MAX_FRAME_BYTES, MAX_PAIRING_FRAME_BYTES, PROTOCOL_VERSION,
    link::{Link, LinkError, LinkKind, PeerTrustStore},
    pairing::{DeviceKind, PairedDevice, PairingError, PairingSession, QrPayload, now_unix_ms},
    proto::{
        Body, Envelope, PairRequest, PairResponse, read_framed_envelope, write_framed_envelope,
    },
};

/// ALPN identifier for PhoneBridge QUIC connections over iroh.
pub const PHONEBRIDGE_ALPN: &[u8] = b"phonebridge/1";

/// Live `iroh` connection wrapped as a [`Link`].
pub struct IrohLink {
    conn: Connection,
    send: Mutex<SendStream>,
    recv: Mutex<RecvStream>,
    alive: AtomicBool,
}

impl IrohLink {
    /// Wraps an already-opened control bi-stream on an `iroh` [`Connection`].
    pub fn new(conn: Connection, send: SendStream, recv: RecvStream) -> Self {
        Self {
            conn,
            send: Mutex::new(send),
            recv: Mutex::new(recv),
            alive: AtomicBool::new(true),
        }
    }

    /// Returns current round-trip time estimate for the selected path, if any.
    pub fn rtt_ms(&self) -> Option<u64> {
        let paths = self.conn.paths();
        paths
            .iter()
            .find(|p| p.is_selected())
            .map(|p| p.rtt().as_millis() as u64)
    }
}

#[async_trait]
impl Link for IrohLink {
    fn kind(&self) -> LinkKind {
        let has_direct = self
            .conn
            .paths()
            .iter()
            .any(|p| p.is_selected() && p.is_ip());
        if has_direct {
            LinkKind::IrohDirect
        } else {
            LinkKind::IrohRelay
        }
    }

    fn remote_id(&self) -> EndpointId {
        self.conn.remote_id()
    }

    async fn send_envelope(&self, env: &Envelope) -> Result<(), LinkError> {
        if !self.is_alive() {
            return Err(LinkError::Closed("link marked closed".into()));
        }
        let mut guard = self.send.lock().await;
        if let Err(err) = write_framed_envelope(&mut *guard, env, MAX_FRAME_BYTES).await {
            self.alive.store(false, Ordering::Relaxed);
            return Err(err);
        }
        Ok(())
    }

    async fn recv_envelope(&self) -> Result<Envelope, LinkError> {
        let mut guard = self.recv.lock().await;
        match read_framed_envelope(&mut *guard, MAX_FRAME_BYTES).await {
            Ok(env) => Ok(env),
            Err(err) => {
                self.alive.store(false, Ordering::Relaxed);
                Err(err)
            }
        }
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed) && self.conn.close_reason().is_none()
    }

    fn rtt_ms(&self) -> Option<u64> {
        IrohLink::rtt_ms(self)
    }

    async fn close(&self, reason: &str) {
        self.alive.store(false, Ordering::Relaxed);
        self.conn.close(0u32.into(), reason.as_bytes());
    }
}

/// Outcome of accepting an incoming `iroh` connection.
pub enum AcceptedConnection {
    /// Authenticated connection from an already-trusted peer.
    Trusted(Arc<IrohLink>),
    /// Newly paired peer accepted via a valid single-use pairing token.
    NewlyPaired {
        device: PairedDevice,
        link: Arc<IrohLink>,
    },
    /// Rejected connection (untrusted/revoked/bad token).
    Rejected {
        remote_id: EndpointId,
        reason: String,
    },
}

/// Manages the local `iroh::Endpoint` for accepting and dialing peers.
pub struct IrohNode {
    endpoint: Endpoint,
    identity: DeviceIdentity,
    device_name: String,
    device_kind: DeviceKind,
}

impl IrohNode {
    /// Binds an `iroh` endpoint with the device's persistent Ed25519 identity.
    pub async fn bind(
        identity: DeviceIdentity,
        device_name: impl Into<String>,
        device_kind: DeviceKind,
    ) -> anyhow::Result<Self> {
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(identity.iroh_secret_key())
            .alpns(vec![PHONEBRIDGE_ALPN.to_vec()])
            .bind()
            .await?;
        Ok(Self {
            endpoint,
            identity,
            device_name: device_name.into(),
            device_kind,
        })
    }

    /// Waits until the endpoint has discovered its relay and local/public addresses.
    pub async fn online(&self) {
        self.endpoint.online().await;
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Dials an already-trusted peer by [`EndpointId`].
    pub async fn connect_trusted(&self, peer_id: EndpointId) -> Result<Arc<IrohLink>, LinkError> {
        let conn = self
            .endpoint
            .connect(peer_id, PHONEBRIDGE_ALPN)
            .await
            .map_err(|e| LinkError::Transport(e.to_string()))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| LinkError::Transport(e.to_string()))?;
        Ok(Arc::new(IrohLink::new(conn, send, recv)))
    }

    /// Dials a host using a scanned [`QrPayload`] and completes single-use token pairing.
    pub async fn pair_with_qr(
        &self,
        qr: &QrPayload,
    ) -> Result<(PairedDevice, Arc<IrohLink>), anyhow::Error> {
        let target_id = qr.endpoint_id.parse::<EndpointId>()?;
        let token = qr.token_bytes()?;
        let peer_x25519 = qr.x25519_pub_bytes()?;

        let conn = self.endpoint.connect(target_id, PHONEBRIDGE_ALPN).await?;
        let (mut send, mut recv) = conn.open_bi().await?;

        let req = Envelope {
            version: PROTOCOL_VERSION,
            id: 1,
            reply_to: 0,
            body: Some(Body::PairRequest(PairRequest {
                device_id: self.endpoint_id().to_string(),
                device_name: self.device_name.clone(),
                device_kind: self.device_kind as i32,
                token: token.to_vec(),
                x25519_pub: self.identity.x25519_public().to_vec(),
            })),
        };
        write_framed_envelope(&mut send, &req, MAX_PAIRING_FRAME_BYTES).await?;

        let mut resp = None;
        for _ in 0..16 {
            let resp_env = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                read_framed_envelope(&mut recv, MAX_PAIRING_FRAME_BYTES),
            )
            .await
            .map_err(|_| anyhow::anyhow!("timed out waiting for pairing response"))??;
            if let Some(Body::PairResponse(r)) = resp_env.body {
                resp = Some(r);
                break;
            }
        }
        let Some(resp) = resp else {
            conn.close(1u32.into(), b"unexpected_pair_resp");
            anyhow::bail!("unexpected handshake response from peer (missing PairResponse)");
        };
        if !resp.accepted {
            conn.close(1u32.into(), b"pair_rejected");
            anyhow::bail!("pairing rejected: {}", resp.reason);
        }
        if resp.device_id != qr.endpoint_id {
            conn.close(1u32.into(), b"peer_id_mismatch");
            anyhow::bail!("pairing peer endpoint_id mismatch");
        }
        let resp_x25519: [u8; 32] = resp
            .x25519_pub
            .try_into()
            .map_err(|_| PairingError::InvalidX25519Key)?;
        if resp_x25519 != peer_x25519 {
            conn.close(1u32.into(), b"x25519_mismatch");
            anyhow::bail!("pairing peer x25519 key did not match QR code");
        }

        let device = PairedDevice {
            endpoint_id: resp.device_id,
            name: resp.device_name,
            kind: DeviceKind::try_from(resp.device_kind)
                .unwrap_or(DeviceKind::Unspecified)
                .into(),
            x25519_pub: peer_x25519,
            paired_at_unix_ms: now_unix_ms(),
            revoked: false,
            capabilities: Default::default(),
        };
        Ok((device, Arc::new(IrohLink::new(conn, send, recv))))
    }

    /// Accepts the next incoming connection, enforcing `trust_store` or consuming `pairing_session`.
    pub async fn accept_next(
        &self,
        trust_store: &dyn PeerTrustStore,
        pairing_session: Option<&Mutex<Option<PairingSession>>>,
    ) -> Option<Result<AcceptedConnection, LinkError>> {
        let incoming = self.endpoint.accept().await?;
        let conn = match incoming.await {
            Ok(c) => c,
            Err(e) => return Some(Err(LinkError::Transport(e.to_string()))),
        };
        let remote_id = conn.remote_id();

        if trust_store.is_trusted(&remote_id).await {
            return match conn.accept_bi().await {
                Ok((send, recv)) => Some(Ok(AcceptedConnection::Trusted(Arc::new(IrohLink::new(
                    conn, send, recv,
                ))))),
                Err(e) => Some(Err(LinkError::Transport(e.to_string()))),
            };
        }

        // Untrusted peer: only permitted to perform a single-use pairing handshake if active.
        let Some(session_lock) = pairing_session else {
            conn.close(1u32.into(), b"unpaired");
            return Some(Ok(AcceptedConnection::Rejected {
                remote_id,
                reason: "unpaired device rejected".into(),
            }));
        };

        let has_active = {
            let guard = session_lock.lock().await;
            guard.as_ref().is_some_and(|s| s.is_active(now_unix_ms()))
        };
        if !has_active {
            conn.close(1u32.into(), b"unpaired");
            return Some(Ok(AcceptedConnection::Rejected {
                remote_id,
                reason: "unpaired device rejected (no active pairing session)".into(),
            }));
        }

        Some(
            self.handle_incoming_pairing(conn, remote_id, session_lock)
                .await,
        )
    }

    async fn handle_incoming_pairing(
        &self,
        conn: Connection,
        remote_id: EndpointId,
        session_lock: &Mutex<Option<PairingSession>>,
    ) -> Result<AcceptedConnection, LinkError> {
        let (mut send, mut recv) = conn
            .accept_bi()
            .await
            .map_err(|e| LinkError::Transport(e.to_string()))?;
        let env = read_framed_envelope(&mut recv, MAX_PAIRING_FRAME_BYTES).await?;
        let req = match env.body {
            Some(Body::PairRequest(r)) => r,
            _ => {
                conn.close(1u32.into(), b"expected_pair_request");
                return Ok(AcceptedConnection::Rejected {
                    remote_id,
                    reason: "expected PairRequest".into(),
                });
            }
        };

        if req.device_id != remote_id.to_string() {
            let _ = self
                .send_pair_reject(&mut send, env.id, "endpoint_id mismatch")
                .await;
            conn.close(1u32.into(), b"id_mismatch");
            return Ok(AcceptedConnection::Rejected {
                remote_id,
                reason: "PairRequest device_id mismatch".into(),
            });
        }

        let peer_x25519: [u8; 32] = match req.x25519_pub.try_into() {
            Ok(k) => k,
            Err(_) => {
                let _ = self
                    .send_pair_reject(&mut send, env.id, "invalid x25519 key")
                    .await;
                conn.close(1u32.into(), b"invalid_x25519");
                return Ok(AcceptedConnection::Rejected {
                    remote_id,
                    reason: "invalid x25519 public key".into(),
                });
            }
        };

        let verify_res = {
            let mut guard = session_lock.lock().await;
            match guard.as_mut() {
                Some(sess) => sess.verify_and_consume(&req.token, now_unix_ms()),
                None => Err(PairingError::NoActiveSession),
            }
        };

        if let Err(err) = verify_res {
            let msg = err.to_string();
            let _ = self.send_pair_reject(&mut send, env.id, &msg).await;
            conn.close(1u32.into(), b"bad_token");
            return Ok(AcceptedConnection::Rejected {
                remote_id,
                reason: msg,
            });
        }

        let resp = Envelope {
            version: PROTOCOL_VERSION,
            id: env.id + 1,
            reply_to: env.id,
            body: Some(Body::PairResponse(PairResponse {
                accepted: true,
                device_id: self.endpoint_id().to_string(),
                device_name: self.device_name.clone(),
                device_kind: self.device_kind as i32,
                x25519_pub: self.identity.x25519_public().to_vec(),
                reason: String::new(),
            })),
        };
        write_framed_envelope(&mut send, &resp, MAX_PAIRING_FRAME_BYTES).await?;

        let device = PairedDevice {
            endpoint_id: remote_id.to_string(),
            name: req.device_name,
            kind: DeviceKind::try_from(req.device_kind)
                .unwrap_or(DeviceKind::Unspecified)
                .into(),
            x25519_pub: peer_x25519,
            paired_at_unix_ms: now_unix_ms(),
            revoked: false,
            capabilities: Default::default(),
        };

        Ok(AcceptedConnection::NewlyPaired {
            device,
            link: Arc::new(IrohLink::new(conn, send, recv)),
        })
    }

    async fn send_pair_reject(
        &self,
        send: &mut SendStream,
        reply_to: u64,
        reason: &str,
    ) -> Result<(), LinkError> {
        let resp = Envelope {
            version: PROTOCOL_VERSION,
            id: reply_to + 1,
            reply_to,
            body: Some(Body::PairResponse(PairResponse {
                accepted: false,
                device_id: self.endpoint_id().to_string(),
                device_name: self.device_name.clone(),
                device_kind: self.device_kind as i32,
                x25519_pub: Vec::new(),
                reason: reason.to_string(),
            })),
        };
        write_framed_envelope(send, &resp, MAX_PAIRING_FRAME_BYTES).await
    }

    pub async fn close(self) {
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use tokio::sync::RwLock;

    use super::*;
    use crate::proto::{Ping, Pong};

    struct MemoryTrust(RwLock<HashSet<EndpointId>>);

    #[async_trait]
    impl PeerTrustStore for MemoryTrust {
        async fn is_trusted(&self, peer: &EndpointId) -> bool {
            self.0.read().await.contains(peer)
        }
    }

    #[tokio::test]
    async fn rejects_unpaired_and_pairs_with_single_use_qr_then_pings() {
        let host_id = DeviceIdentity::generate();
        let phone_id = DeviceIdentity::generate();
        let rogue_id = DeviceIdentity::generate();

        let host = Arc::new(
            IrohNode::bind(host_id.clone(), "fedora-laptop", DeviceKind::Linux)
                .await
                .unwrap(),
        );
        let phone = IrohNode::bind(phone_id.clone(), "poco-c65", DeviceKind::Android)
            .await
            .unwrap();
        let rogue = IrohNode::bind(rogue_id, "rogue", DeviceKind::Android)
            .await
            .unwrap();

        tokio::join!(host.online(), phone.online(), rogue.online());

        let trust = Arc::new(MemoryTrust(RwLock::new(HashSet::new())));
        let session = Arc::new(Mutex::new(None::<PairingSession>));

        // 1. Rogue peer without active pairing must be rejected.
        let host_clone = host.clone();
        let trust_clone = trust.clone();
        let sess_clone = session.clone();
        let reject_task = tokio::spawn(async move {
            host_clone
                .accept_next(&*trust_clone, Some(&sess_clone))
                .await
        });

        let rogue_conn = rogue
            .connect_trusted(host.endpoint_id())
            .await
            .expect("QUIC handshake completes before app-level reject");
        let _ = rogue_conn.recv_envelope().await;
        match reject_task.await.unwrap().unwrap().unwrap() {
            AcceptedConnection::Rejected { .. } => {}
            _ => panic!("expected rogue connection to be rejected"),
        }

        // 2. Host creates QR offer; phone pairs using it and exchanges Ping/Pong.
        let offer = PairingSession::new_offer(
            host.endpoint_id(),
            "fedora-laptop",
            host_id.x25519_public(),
            now_unix_ms(),
        );
        *session.lock().await = Some(offer.session);

        let host_clone = host.clone();
        let trust_clone = trust.clone();
        let sess_clone = session.clone();
        let accept_task = tokio::spawn(async move {
            host_clone
                .accept_next(&*trust_clone, Some(&sess_clone))
                .await
        });

        let (paired, phone_link) = phone.pair_with_qr(&offer.qr).await.unwrap();
        assert_eq!(paired.name, "fedora-laptop");
        assert!(!paired.capabilities.clipboard);

        let host_link = match accept_task.await.unwrap().unwrap().unwrap() {
            AcceptedConnection::NewlyPaired { device, link } => {
                assert_eq!(device.name, "poco-c65");
                trust
                    .0
                    .write()
                    .await
                    .insert(device.parsed_endpoint_id().unwrap());
                link
            }
            _ => panic!("expected NewlyPaired"),
        };

        // 3. Ping -> Pong over the live IrohLink.
        phone_link
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 10,
                reply_to: 0,
                body: Some(Body::Ping(Ping { timestamp_ms: 1234 })),
            })
            .await
            .unwrap();

        let incoming = host_link.recv_envelope().await.unwrap();
        assert!(matches!(incoming.body, Some(Body::Ping(_))));
        host_link
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 11,
                reply_to: incoming.id,
                body: Some(Body::Pong(Pong {
                    timestamp_ms: 1234,
                    device_name: "fedora-laptop".into(),
                })),
            })
            .await
            .unwrap();

        let pong = phone_link.recv_envelope().await.unwrap();
        assert!(matches!(pong.body, Some(Body::Pong(_))));

        phone_link.close("test done").await;
        host_link.close("test done").await;

        // 4. Re-pairing while already trusted and receiving unsolicited server frame before PairResponse.
        let offer2 = PairingSession::new_offer(
            host.endpoint_id(),
            "fedora-laptop",
            host_id.x25519_public(),
            now_unix_ms(),
        );
        *session.lock().await = Some(offer2.session);
        let host_clone = host.clone();
        let trust_clone = trust.clone();
        let sess_clone = session.clone();
        let accept_task = tokio::spawn(async move {
            host_clone
                .accept_next(&*trust_clone, Some(&sess_clone))
                .await
        });
        let phone_task = tokio::spawn(async move { phone.pair_with_qr(&offer2.qr).await });

        let host_link2 = match accept_task.await.unwrap().unwrap().unwrap() {
            AcceptedConnection::Trusted(link) => link,
            _ => panic!("expected Trusted for already-paired peer"),
        };
        // Simulate daemon pushing RemoteCommandList before reading PairRequest.
        host_link2
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 1,
                reply_to: 0,
                body: Some(Body::Ping(Ping { timestamp_ms: 9 })),
            })
            .await
            .unwrap();
        let incoming_pair = host_link2.recv_envelope().await.unwrap();
        let req = match incoming_pair.body {
            Some(Body::PairRequest(r)) => r,
            other => panic!("expected PairRequest, got {other:?}"),
        };
        let tok_res = {
            let mut g = session.lock().await;
            g.as_mut()
                .unwrap()
                .verify_and_consume(&req.token, now_unix_ms())
        };
        assert!(tok_res.is_ok());
        host_link2
            .send_envelope(&Envelope {
                version: PROTOCOL_VERSION,
                id: 2,
                reply_to: incoming_pair.id,
                body: Some(Body::PairResponse(PairResponse {
                    accepted: true,
                    device_id: host.endpoint_id().to_string(),
                    device_name: "fedora-laptop".into(),
                    device_kind: DeviceKind::Linux as i32,
                    x25519_pub: host_id.x25519_public().to_vec(),
                    reason: String::new(),
                })),
            })
            .await
            .unwrap();

        let (re_paired, phone_link2) = phone_task.await.unwrap().unwrap();
        assert_eq!(re_paired.endpoint_id, host.endpoint_id().to_string());
        phone_link2.close("test done").await;
        host_link2.close("test done").await;

        rogue.close().await;
        if let Ok(h) = Arc::try_unwrap(host) {
            h.close().await;
        }
    }
}
