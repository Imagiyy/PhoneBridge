//! UniFFI bindings exposing `phonebridge-core` to the Android Kotlin app.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use iroh::EndpointId;
use phonebridge_core::{
    DeviceIdentity, DeviceKind, Envelope, IrohLink, IrohNode, Link, PROTOCOL_VERSION, PairedDevice,
    PeerTrustStore, QrPayload,
    iroh_link::AcceptedConnection,
    pairing::now_unix_ms,
    proto::{Body, Ping, Pong},
};
use tokio::{
    runtime::Runtime,
    sync::{Mutex, RwLock, oneshot},
};
use tracing::warn;

uniffi::setup_scaffolding!();

#[cfg(target_os = "android")]
static INIT_ANDROID_CTX: std::sync::Once = std::sync::Once::new();

/// Initializes `ndk_context` once from Android (`NativeBridge.initAndroidContext(context)`).
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_phonebridge_android_NativeBridge_initAndroidContext(
    env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    context: jni::objects::JObject<'_>,
) {
    INIT_ANDROID_CTX.call_once(|| {
        if let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(context)) {
            let raw_vm = vm.get_java_vm_pointer().cast();
            let raw_ctx = global.as_raw().cast();
            std::mem::forget(global);
            unsafe {
                ndk_context::initialize_android_context(raw_vm, raw_ctx);
            }
        }
    });
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("{msg}")]
    Msg { msg: String },
}

impl From<anyhow::Error> for FfiError {
    fn from(value: anyhow::Error) -> Self {
        Self::Msg {
            msg: value.to_string(),
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PeerInfo {
    pub endpoint_id: String,
    pub name: String,
    pub paired_at_unix_ms: u64,
    pub revoked: bool,
    pub connected: bool,
    pub link_kind: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PingResult {
    pub endpoint_id: String,
    pub device_name: String,
    pub rtt_ms: u64,
    pub link_kind: String,
}

/// Generates a fresh 64-byte identity secret blob for Android Keystore AES encryption.
#[uniffi::export]
pub fn generate_identity_blob() -> Vec<u8> {
    DeviceIdentity::generate().to_secret_blob().to_vec()
}

struct FilePeerStore {
    path: PathBuf,
    devices: std::sync::RwLock<HashMap<String, PairedDevice>>,
}

impl FilePeerStore {
    fn open(state_dir: &str) -> Result<Self, FfiError> {
        let dir = PathBuf::from(state_dir);
        fs::create_dir_all(&dir).map_err(|e| FfiError::Msg {
            msg: format!("create state dir: {e}"),
        })?;
        let path = dir.join("peers.json");
        let map = if path.exists() {
            let raw = fs::read_to_string(&path).map_err(|e| FfiError::Msg {
                msg: format!("read peers.json: {e}"),
            })?;
            let list: Vec<PairedDevice> = serde_json::from_str(&raw).unwrap_or_default();
            list.into_iter()
                .map(|d| (d.endpoint_id.clone(), d))
                .collect()
        } else {
            HashMap::new()
        };
        Ok(Self {
            path,
            devices: std::sync::RwLock::new(map),
        })
    }

    fn persist_locked(&self, map: &HashMap<String, PairedDevice>) -> Result<(), FfiError> {
        let list: Vec<&PairedDevice> = map.values().collect();
        let json = serde_json::to_string_pretty(&list).map_err(|e| FfiError::Msg {
            msg: e.to_string(),
        })?;
        fs::write(&self.path, json).map_err(|e| FfiError::Msg {
            msg: format!("write peers.json: {e}"),
        })?;
        Ok(())
    }

    fn upsert(&self, device: PairedDevice) -> Result<(), FfiError> {
        let mut guard = self.devices.write().expect("peers lock");
        guard.insert(device.endpoint_id.clone(), device);
        self.persist_locked(&guard)
    }

    fn list(&self) -> Vec<PairedDevice> {
        self.devices
            .read()
            .expect("peers lock")
            .values()
            .cloned()
            .collect()
    }

    fn get(&self, endpoint_id: &str) -> Option<PairedDevice> {
        self.devices
            .read()
            .expect("peers lock")
            .get(endpoint_id)
            .cloned()
    }

    fn revoke(&self, endpoint_id: &str) -> Result<bool, FfiError> {
        let mut guard = self.devices.write().expect("peers lock");
        if let Some(dev) = guard.get_mut(endpoint_id) {
            dev.revoked = true;
            self.persist_locked(&guard)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

#[async_trait]
impl PeerTrustStore for FilePeerStore {
    async fn is_trusted(&self, peer: &EndpointId) -> bool {
        let id = peer.to_string();
        self.devices
            .read()
            .expect("peers lock")
            .get(&id)
            .is_some_and(|d| !d.revoked)
    }
}

struct LivePeer {
    link: Arc<IrohLink>,
    generation: u64,
}

struct NodeInner {
    node: Arc<IrohNode>,
    store: Arc<FilePeerStore>,
    device_name: String,
    peers: RwLock<HashMap<EndpointId, LivePeer>>,
    pending_pings: Mutex<HashMap<u64, oneshot::Sender<Pong>>>,
    next_msg_id: AtomicU64,
    next_gen: AtomicU64,
}

impl NodeInner {
    async fn accept_loop(self: Arc<Self>) {
        while let Some(res) = self.node.accept_next(&*self.store, None).await {
            match res {
                Ok(AcceptedConnection::Trusted(link)) => {
                    self.install_link(link).await;
                }
                Ok(AcceptedConnection::NewlyPaired { .. }) => {}
                Ok(AcceptedConnection::Rejected { .. }) => {}
                Err(err) => warn!("accept error: {err}"),
            }
        }
    }

    async fn reconnect_loop(self: Arc<Self>) {
        let mut backoff = 2u64;
        loop {
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            let devs = self.store.list();
            let mut any_disconnected = false;
            for dev in devs.into_iter().filter(|d| !d.revoked) {
                let Ok(peer_id) = dev.parsed_endpoint_id() else {
                    continue;
                };
                let alive = self
                    .peers
                    .read()
                    .await
                    .get(&peer_id)
                    .is_some_and(|p| p.link.is_alive());
                if alive {
                    continue;
                }
                any_disconnected = true;
                if let Ok(Ok(link)) =
                    tokio::time::timeout(Duration::from_secs(6), self.node.connect_trusted(peer_id))
                        .await
                {
                    self.install_link(link).await;
                    backoff = 2;
                }
            }
            backoff = if any_disconnected {
                (backoff * 2).min(20)
            } else {
                4
            };
        }
    }

    async fn install_link(self: &Arc<Self>, link: Arc<IrohLink>) {
        let peer_id = link.remote_id();
        let generation = self.next_gen.fetch_add(1, Ordering::Relaxed);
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
            prev.link.close("replaced").await;
        }
        let inner = self.clone();
        tokio::spawn(async move {
            inner.reader_loop(peer_id, generation, link).await;
        });
    }

    async fn reader_loop(self: Arc<Self>, peer_id: EndpointId, generation: u64, link: Arc<IrohLink>) {
        loop {
            match link.recv_envelope().await {
                Ok(env) => self.dispatch(&link, env).await,
                Err(_) => break,
            }
        }
        let mut guard = self.peers.write().await;
        if guard.get(&peer_id).is_some_and(|p| p.generation == generation) {
            guard.remove(&peer_id);
        }
    }

    async fn dispatch(&self, link: &Arc<IrohLink>, env: Envelope) {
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
                let _ = link.send_envelope(&pong).await;
            }
            Some(Body::Pong(pong)) => {
                if let Some(tx) = self.pending_pings.lock().await.remove(&env.reply_to) {
                    let _ = tx.send(pong);
                }
            }
            _ => {}
        }
    }

    async fn ping_with_recovery(self: &Arc<Self>, peer_id: EndpointId) -> Result<PingResult, FfiError> {
        let dev = self
            .store
            .get(&peer_id.to_string())
            .ok_or_else(|| FfiError::Msg {
                msg: "peer not paired".into(),
            })?;
        if dev.revoked {
            return Err(FfiError::Msg {
                msg: "peer is revoked".into(),
            });
        }

        let mut last_err = String::from("ping failed");
        for attempt in 0..2 {
            let link = if attempt == 0 {
                if let Some(existing) = self
                    .peers
                    .read()
                    .await
                    .get(&peer_id)
                    .map(|p| p.link.clone())
                    .filter(|l| l.is_alive())
                {
                    existing
                } else {
                    match tokio::time::timeout(
                        Duration::from_secs(8),
                        self.node.connect_trusted(peer_id),
                    )
                    .await
                    {
                        Ok(Ok(fresh)) => {
                            self.install_link(fresh.clone()).await;
                            fresh
                        }
                        Ok(Err(e)) => {
                            last_err = e.to_string();
                            continue;
                        }
                        Err(_) => {
                            last_err = "connect timeout".into();
                            continue;
                        }
                    }
                }
            } else {
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    self.node.connect_trusted(peer_id),
                )
                .await
                {
                    Ok(Ok(fresh)) => {
                        self.install_link(fresh.clone()).await;
                        fresh
                    }
                    Ok(Err(e)) => {
                        last_err = e.to_string();
                        continue;
                    }
                    Err(_) => {
                        last_err = "reconnect timeout".into();
                        continue;
                    }
                }
            };

            let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            self.pending_pings.lock().await.insert(msg_id, tx);

            let env = Envelope {
                version: PROTOCOL_VERSION,
                id: msg_id,
                reply_to: 0,
                body: Some(Body::Ping(Ping {
                    timestamp_ms: now_unix_ms() as i64,
                })),
            };
            let t0 = Instant::now();
            if let Err(e) = link.send_envelope(&env).await {
                self.pending_pings.lock().await.remove(&msg_id);
                link.close("send failed").await;
                last_err = e.to_string();
                continue;
            }
            match tokio::time::timeout(Duration::from_secs(6), rx).await {
                Ok(Ok(pong)) => {
                    return Ok(PingResult {
                        endpoint_id: peer_id.to_string(),
                        device_name: pong.device_name,
                        rtt_ms: t0.elapsed().as_millis() as u64,
                        link_kind: format!("{:?}", link.kind()),
                    });
                }
                _ => {
                    self.pending_pings.lock().await.remove(&msg_id);
                    link.close("ping timeout").await;
                    last_err = "ping timed out".into();
                }
            }
        }

        Err(FfiError::Msg { msg: last_err })
    }
}

#[derive(uniffi::Object)]
pub struct PhoneBridgeCore {
    rt: Runtime,
    identity: DeviceIdentity,
    device_name: String,
    store: Arc<FilePeerStore>,
    inner: std::sync::Mutex<Option<Arc<NodeInner>>>,
    online: AtomicBool,
}

#[uniffi::export]
impl PhoneBridgeCore {
    #[uniffi::constructor]
    pub fn new(
        secret_blob: Vec<u8>,
        device_name: String,
        state_dir: String,
    ) -> Result<Arc<Self>, FfiError> {
        let identity = DeviceIdentity::from_secret_blob(&secret_blob)
            .map_err(|e| FfiError::Msg { msg: e.to_string() })?;
        let store = Arc::new(FilePeerStore::open(&state_dir)?);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| FfiError::Msg { msg: e.to_string() })?;

        Ok(Arc::new(Self {
            rt,
            identity,
            device_name,
            store,
            inner: std::sync::Mutex::new(None),
            online: AtomicBool::new(false),
        }))
    }

    pub fn endpoint_id(&self) -> String {
        self.identity.endpoint_id().to_string()
    }

    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    pub fn start(&self) -> Result<(), FfiError> {
        if self.inner.lock().expect("inner lock").is_some() {
            return Ok(());
        }
        let identity = self.identity.clone();
        let name = self.device_name.clone();
        let store = self.store.clone();

        let inner = self.rt.block_on(async move {
            let node = Arc::new(IrohNode::bind(identity, name.clone(), DeviceKind::Android).await?);
            node.online().await;
            let inner = Arc::new(NodeInner {
                node,
                store,
                device_name: name,
                peers: RwLock::new(HashMap::new()),
                pending_pings: Mutex::new(HashMap::new()),
                next_msg_id: AtomicU64::new(1),
                next_gen: AtomicU64::new(1),
            });
            let acc = inner.clone();
            tokio::spawn(async move { acc.accept_loop().await });
            let rec = inner.clone();
            tokio::spawn(async move { rec.reconnect_loop().await });
            Ok::<_, anyhow::Error>(inner)
        })?;

        *self.inner.lock().expect("inner lock") = Some(inner);
        self.online.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn pair_with_qr(&self, qr_json: String) -> Result<PeerInfo, FfiError> {
        let inner = self
            .inner
            .lock()
            .expect("inner lock")
            .clone()
            .ok_or_else(|| FfiError::Msg {
                msg: "core not started".into(),
            })?;
        let qr = QrPayload::from_json(&qr_json).map_err(|e| FfiError::Msg { msg: e.to_string() })?;

        let (device, link) = self.rt.block_on(async {
            let (dev, link) = inner.node.pair_with_qr(&qr).await?;
            inner.store.upsert(dev.clone())?;
            inner.install_link(link.clone()).await;
            Ok::<_, anyhow::Error>((dev, link))
        })?;

        Ok(PeerInfo {
            endpoint_id: device.endpoint_id,
            name: device.name,
            paired_at_unix_ms: device.paired_at_unix_ms,
            revoked: device.revoked,
            connected: link.is_alive(),
            link_kind: format!("{:?}", link.kind()),
        })
    }

    pub fn ping_peer(&self, endpoint_id: Option<String>) -> Result<PingResult, FfiError> {
        let inner = self
            .inner
            .lock()
            .expect("inner lock")
            .clone()
            .ok_or_else(|| FfiError::Msg {
                msg: "core not started".into(),
            })?;

        let target = match endpoint_id {
            Some(id) => id.parse::<EndpointId>().map_err(|e| FfiError::Msg {
                msg: e.to_string(),
            })?,
            None => {
                let active: Vec<_> = inner
                    .store
                    .list()
                    .into_iter()
                    .filter(|d| !d.revoked)
                    .collect();
                match active.len() {
                    1 => active[0]
                        .parsed_endpoint_id()
                        .map_err(|e| FfiError::Msg { msg: e.to_string() })?,
                    0 => {
                        return Err(FfiError::Msg {
                            msg: "no paired devices".into(),
                        });
                    }
                    n => {
                        return Err(FfiError::Msg {
                            msg: format!("{n} paired devices; specify endpoint_id"),
                        });
                    }
                }
            }
        };

        self.rt.block_on(inner.ping_with_recovery(target))
    }

    pub fn list_peers(&self) -> Vec<PeerInfo> {
        let maybe_inner = self.inner.lock().expect("inner lock").clone();
        let devs = self.store.list();
        self.rt.block_on(async move {
            let live_map = match maybe_inner {
                Some(ref inner) => Some(inner.peers.read().await),
                None => None,
            };
            devs.into_iter()
                .map(|d| {
                    let live = d
                        .parsed_endpoint_id()
                        .ok()
                        .and_then(|id| live_map.as_ref().and_then(|m| m.get(&id)))
                        .filter(|p| p.link.is_alive());
                    PeerInfo {
                        endpoint_id: d.endpoint_id,
                        name: d.name,
                        paired_at_unix_ms: d.paired_at_unix_ms,
                        revoked: d.revoked,
                        connected: live.is_some(),
                        link_kind: live
                            .map(|p| format!("{:?}", p.link.kind()))
                            .unwrap_or_else(|| "Offline".into()),
                    }
                })
                .collect()
        })
    }

    pub fn revoke_peer(&self, endpoint_id: String) -> Result<(), FfiError> {
        let changed = self.store.revoke(&endpoint_id)?;
        if !changed {
            return Err(FfiError::Msg {
                msg: format!("unknown peer {endpoint_id}"),
            });
        }
        if let Some(inner) = self.inner.lock().expect("inner lock").clone() {
            if let Ok(parsed) = endpoint_id.parse::<EndpointId>() {
                self.rt.block_on(async move {
                    if let Some(live) = inner.peers.write().await.remove(&parsed) {
                        live.link.close("revoked").await;
                    }
                });
            }
        }
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(inner) = self.inner.lock().expect("inner lock").take() {
            self.online.store(false, Ordering::Relaxed);
            self.rt.block_on(async move {
                let mut guard = inner.peers.write().await;
                for (_, peer) in guard.drain() {
                    peer.link.close("stopped").await;
                }
            });
        }
    }
}
