//! Core daemon state, iroh link supervision, reconnect loop, and Unix socket IPC server.

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use iroh::EndpointId;
use phonebridge_core::{
    DeviceIdentity, DeviceKind, Envelope, IrohLink, IrohNode, Link, LinkKind, PROTOCOL_VERSION,
    PairingSession,
    ipc::{DeviceStatus, IpcRequest, IpcResponse},
    iroh_link::AcceptedConnection,
    pairing::now_unix_ms,
    proto::{Body, Ping, Pong},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{Mutex, RwLock, oneshot},
};
use tracing::{info, warn};

use crate::store::DeviceStore;

struct LivePeer {
    link: Arc<IrohLink>,
    generation: u64,
}

/// Shared state for `phoned`.
pub struct DaemonState {
    identity: DeviceIdentity,
    device_name: String,
    node: Arc<IrohNode>,
    store: Arc<DeviceStore>,
    pairing_session: Mutex<Option<PairingSession>>,
    peers: RwLock<HashMap<EndpointId, LivePeer>>,
    pending_pings: Mutex<HashMap<u64, oneshot::Sender<Pong>>>,
    next_msg_id: AtomicU64,
    next_link_gen: AtomicU64,
}

impl DaemonState {
    /// Initializes the daemon state and binds the `iroh` endpoint.
    pub async fn new(
        identity: DeviceIdentity,
        device_name: String,
        store: Arc<DeviceStore>,
    ) -> Result<Arc<Self>> {
        let node = Arc::new(
            IrohNode::bind(identity.clone(), device_name.clone(), DeviceKind::Linux).await?,
        );
        node.online().await;
        info!(endpoint_id = %node.endpoint_id().fmt_short(), "iroh endpoint online");

        Ok(Arc::new(Self {
            identity,
            device_name,
            node,
            store,
            pairing_session: Mutex::new(None),
            peers: RwLock::new(HashMap::new()),
            pending_pings: Mutex::new(HashMap::new()),
            next_msg_id: AtomicU64::new(1),
            next_link_gen: AtomicU64::new(1),
        }))
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.node.endpoint_id()
    }

    /// Runs the accept loop, reconnect loop, and Unix socket IPC server until shutdown.
    pub async fn run(self: Arc<Self>, sock_path: &Path) -> Result<()> {
        if let Some(parent) = sock_path.parent() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        if sock_path.exists() {
            let _ = fs::remove_file(sock_path);
        }

        let listener = UnixListener::bind(sock_path)
            .with_context(|| format!("bind {}", sock_path.display()))?;
        fs::set_permissions(sock_path, fs::Permissions::from_mode(0o600))?;
        info!(sock = %sock_path.display(), "phoned IPC listening");

        let accept_state = self.clone();
        tokio::spawn(async move { accept_state.accept_loop().await });

        let reconnect_state = self.clone();
        tokio::spawn(async move { reconnect_state.reconnect_loop().await });

        loop {
            let (stream, _) = listener.accept().await?;
            let state = self.clone();
            tokio::spawn(async move {
                if let Err(err) = handle_ipc_client(state, stream).await {
                    warn!("IPC client error: {err}");
                }
            });
        }
    }

    async fn accept_loop(self: Arc<Self>) {
        while let Some(res) = self
            .node
            .accept_next(&*self.store, Some(&self.pairing_session))
            .await
        {
            match res {
                Ok(AcceptedConnection::Trusted(link)) => {
                    let remote = link.remote_id();
                    info!(peer = %remote.fmt_short(), kind = ?link.kind(), "accepted trusted peer");
                    self.install_link(link).await;
                }
                Ok(AcceptedConnection::NewlyPaired { device, link }) => {
                    info!(peer = %device.endpoint_id, name = %device.name, "paired new device");
                    if let Err(err) = self.store.upsert(&device) {
                        warn!("failed to persist newly paired device: {err}");
                        link.close("persistence failed").await;
                        continue;
                    }
                    self.install_link(link).await;
                }
                Ok(AcceptedConnection::Rejected { remote_id, reason }) => {
                    warn!(peer = %remote_id.fmt_short(), %reason, "rejected incoming peer");
                }
                Err(err) => warn!("accept error: {err}"),
            }
        }
    }

    async fn reconnect_loop(self: Arc<Self>) {
        let mut backoff_secs = 2u64;
        loop {
            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
            let devices = match self.store.list() {
                Ok(list) => list,
                Err(_) => continue,
            };

            let mut any_disconnected = false;
            for dev in devices.into_iter().filter(|d| !d.revoked) {
                let Ok(peer_id) = dev.parsed_endpoint_id() else {
                    continue;
                };
                if self.has_live_link(&peer_id).await {
                    continue;
                }
                any_disconnected = true;
                match tokio::time::timeout(Duration::from_secs(6), self.node.connect_trusted(peer_id))
                    .await
                {
                    Ok(Ok(link)) => {
                        info!(peer = %peer_id.fmt_short(), "reconnected to paired peer");
                        self.install_link(link).await;
                        backoff_secs = 2;
                    }
                    Ok(Err(_)) | Err(_) => {}
                }
            }
            if any_disconnected {
                backoff_secs = (backoff_secs * 2).min(20);
            } else {
                backoff_secs = 4;
            }
        }
    }

    async fn has_live_link(&self, peer_id: &EndpointId) -> bool {
        let guard = self.peers.read().await;
        guard.get(peer_id).is_some_and(|p| p.link.is_alive())
    }

    async fn install_link(self: &Arc<Self>, link: Arc<IrohLink>) {
        let peer_id = link.remote_id();
        let generation = self.next_link_gen.fetch_add(1, Ordering::Relaxed);
        let old = {
            let mut guard = self.peers.write().await;
            guard.insert(
                peer_id,
                LivePeer {
                    link: link.clone(),
                    generation,
                },
            )
        };
        if let Some(prev) = old {
            prev.link.close("replaced by newer link").await;
        }

        let state = self.clone();
        tokio::spawn(async move {
            state.reader_loop(peer_id, generation, link).await;
        });
    }

    async fn reader_loop(
        self: Arc<Self>,
        peer_id: EndpointId,
        generation: u64,
        link: Arc<IrohLink>,
    ) {
        loop {
            match link.recv_envelope().await {
                Ok(env) => self.dispatch_envelope(&link, env).await,
                Err(err) => {
                    warn!(peer = %peer_id.fmt_short(), "link closed: {err}");
                    break;
                }
            }
        }
        let mut guard = self.peers.write().await;
        if guard.get(&peer_id).is_some_and(|p| p.generation == generation) {
            guard.remove(&peer_id);
        }
    }

    async fn dispatch_envelope(&self, link: &Arc<IrohLink>, env: Envelope) {
        match env.body {
            Some(Body::Ping(ping)) => {
                let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let pong = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: env.id,
                    body: Some(Body::Pong(Pong {
                        timestamp_ms: ping.timestamp_ms,
                        device_name: self.device_name.clone(),
                    })),
                };
                if let Err(err) = link.send_envelope(&pong).await {
                    warn!("failed to send Pong: {err}");
                }
            }
            Some(Body::Pong(pong)) => {
                if let Some(tx) = self.pending_pings.lock().await.remove(&env.reply_to) {
                    let _ = tx.send(pong);
                }
            }
            _ => {}
        }
    }

    async fn get_or_connect_link(&self, state: &Arc<Self>, peer_id: EndpointId) -> Result<Arc<IrohLink>> {
        if let Some(existing) = self.peers.read().await.get(&peer_id).map(|p| p.link.clone()) {
            if existing.is_alive() {
                return Ok(existing);
            }
        }
        let link = tokio::time::timeout(Duration::from_secs(8), self.node.connect_trusted(peer_id))
            .await
            .context("timed out connecting to peer")??;
        state.install_link(link.clone()).await;
        Ok(link)
    }

    async fn send_ping_with_recovery(
        state: &Arc<Self>,
        peer_id: EndpointId,
    ) -> Result<(Pong, u64, LinkKind)> {
        let dev = state
            .store
            .get(&peer_id.to_string())?
            .ok_or_else(|| anyhow::anyhow!("device {peer_id} is not paired"))?;
        if dev.revoked {
            anyhow::bail!("device {peer_id} is revoked");
        }

        // First try existing link; if Wi-Fi toggled and the stream died, reconnect once.
        let mut last_err = None;
        for attempt in 0..2 {
            let link = if attempt == 0 {
                state.get_or_connect_link(state, peer_id).await
            } else {
                match tokio::time::timeout(Duration::from_secs(8), state.node.connect_trusted(peer_id)).await {
                    Ok(Ok(fresh)) => {
                        state.install_link(fresh.clone()).await;
                        Ok(fresh)
                    }
                    Ok(Err(e)) => Err(e.into()),
                    Err(_) => Err(anyhow::anyhow!("reconnect timed out")),
                }
            };

            let link = match link {
                Ok(l) => l,
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            };

            let msg_id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            state.pending_pings.lock().await.insert(msg_id, tx);

            let env = Envelope {
                version: PROTOCOL_VERSION,
                id: msg_id,
                reply_to: 0,
                body: Some(Body::Ping(Ping {
                    timestamp_ms: now_unix_ms() as i64,
                })),
            };

            let t0 = Instant::now();
            if let Err(err) = link.send_envelope(&env).await {
                state.pending_pings.lock().await.remove(&msg_id);
                link.close("ping send failed").await;
                last_err = Some(err.into());
                continue;
            }

            match tokio::time::timeout(Duration::from_secs(6), rx).await {
                Ok(Ok(pong)) => {
                    let rtt_ms = t0.elapsed().as_millis() as u64;
                    return Ok((pong, rtt_ms, link.kind()));
                }
                Ok(Err(_)) | Err(_) => {
                    state.pending_pings.lock().await.remove(&msg_id);
                    link.close("ping timeout").await;
                    last_err = Some(anyhow::anyhow!("ping timed out"));
                }
            }
        }

        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("ping failed")))
    }

    pub async fn handle_request(state: &Arc<Self>, req: IpcRequest) -> IpcResponse {
        match req {
            IpcRequest::Status => {
                let paired = state.store.list().unwrap_or_default();
                let active_paired = paired.iter().filter(|d| !d.revoked).count();
                let peers = state.peers.read().await;
                let connected = peers.values().filter(|p| p.link.is_alive()).count();
                IpcResponse::Status {
                    endpoint_id: state.endpoint_id().to_string(),
                    device_name: state.device_name.clone(),
                    paired_count: active_paired,
                    connected_count: connected,
                }
            }
            IpcRequest::PairStart => {
                let offer = PairingSession::new_offer(
                    state.endpoint_id(),
                    &state.device_name,
                    state.identity.x25519_public(),
                    now_unix_ms(),
                );
                let qr_json = match offer.qr.to_json() {
                    Ok(j) => j,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                *state.pairing_session.lock().await = Some(offer.session);
                IpcResponse::PairOffer {
                    qr: offer.qr,
                    qr_json,
                }
            }
            IpcRequest::ListDevices => match state.store.list() {
                Ok(devs) => {
                    let peers = state.peers.read().await;
                    let devices = devs
                        .into_iter()
                        .map(|d| {
                            let live = d
                                .parsed_endpoint_id()
                                .ok()
                                .and_then(|id| peers.get(&id))
                                .filter(|p| p.link.is_alive());
                            DeviceStatus {
                                endpoint_id: d.endpoint_id,
                                name: d.name,
                                kind: d.kind,
                                revoked: d.revoked,
                                connected: live.is_some(),
                                link_kind: live.map(|p| format!("{:?}", p.link.kind())),
                                capabilities: d.capabilities,
                            }
                        })
                        .collect();
                    IpcResponse::Devices { devices }
                }
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            IpcRequest::Ping { endpoint_id } => {
                let target_id = match resolve_target_peer(&state.store, endpoint_id) {
                    Ok(id) => id,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                match Self::send_ping_with_recovery(state, target_id).await {
                    Ok((pong, rtt_ms, link_kind)) => IpcResponse::Pong {
                        endpoint_id: target_id.to_string(),
                        device_name: pong.device_name,
                        rtt_ms,
                        link_kind: format!("{link_kind:?}"),
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::Unpair { endpoint_id } => match state.store.revoke(&endpoint_id) {
                Ok(true) => {
                    if let Ok(parsed) = endpoint_id.parse::<EndpointId>() {
                        if let Some(live) = state.peers.write().await.remove(&parsed) {
                            live.link.close("revoked").await;
                        }
                    }
                    IpcResponse::Ok {
                        message: format!("revoked {endpoint_id}"),
                    }
                }
                Ok(false) => IpcResponse::Error {
                    message: format!("unknown device {endpoint_id}"),
                },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            IpcRequest::SetCapability {
                endpoint_id,
                capability,
                enabled,
            } => match state.store.set_capability(&endpoint_id, &capability, enabled) {
                Ok(()) => IpcResponse::Ok {
                    message: format!("set {capability}={enabled} on {endpoint_id}"),
                },
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
        }
    }
}

fn resolve_target_peer(store: &DeviceStore, explicit: Option<String>) -> Result<EndpointId> {
    if let Some(id_str) = explicit {
        return Ok(id_str.parse::<EndpointId>()?);
    }
    let active: Vec<_> = store
        .list()?
        .into_iter()
        .filter(|d| !d.revoked)
        .collect();
    match active.len() {
        0 => anyhow::bail!("no paired devices"),
        1 => Ok(active[0].parsed_endpoint_id()?),
        n => anyhow::bail!("{n} paired devices found; pass an endpoint_id"),
    }
}

async fn handle_ipc_client(state: Arc<DaemonState>, stream: UnixStream) -> Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    while reader.read_line(&mut line).await? > 0 {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let resp = match serde_json::from_str::<IpcRequest>(trimmed) {
                Ok(req) => DaemonState::handle_request(&state, req).await,
                Err(e) => IpcResponse::Error {
                    message: format!("invalid IPC request: {e}"),
                },
            };
            let mut out = serde_json::to_string(&resp)?;
            out.push('\n');
            write_half.write_all(out.as_bytes()).await?;
            write_half.flush().await?;
        }
        line.clear();
    }
    Ok(())
}

