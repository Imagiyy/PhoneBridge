//! UniFFI bindings exposing `phonebridge-core` Phase 1 + Phase 2 APIs to Android.

use std::{
    collections::{HashMap, VecDeque},
    fs,
    os::fd::FromRawFd,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use iroh::EndpointId;
use phonebridge_core::{
    Capabilities, DeviceIdentity, DeviceKind, Envelope, IrohNode, Link, LinkKind, NoiseLink,
    PROTOCOL_VERSION, PairedDevice, PeerTrustStore, QrPayload,
    clipboard::ClipboardGuard,
    commands::is_valid_command_id,
    iroh_link::AcceptedConnection,
    pairing::now_unix_ms,
    proto::{
        AudioRoutingSetRequest, AudioStreamKind, BatteryStatus, Body, CallAudioTarget,
        ContactEntry, ContactList, FileAccept, FileDone, FsEntry, FsListResponse, FsManifest,
        FsMutateResponse, FsReadResponse, FsRoot, FsStatResponse, FsWriteResponse, KeyEvent,
        KeyEventKind, MediaCommand, MediaState, NotificationDismiss, NotificationPost, Ping,
        PointerEvent, PointerEventKind, Pong, RemoteCommandExec, SmsMessageItem,
        SmsMessagesResponse, SmsSendResult, SmsThreadSummary, SmsThreadsResponse, SyncChanged,
        SyncEntry as ProtoSyncEntry,
    },
    sanitize::{jail_join, sanitize_desktop_text, sanitize_dial_number, sanitize_rel_path},
    transfer::{
        IncomingFileReceiver, TransferStatus, build_file_accept, build_file_done,
        build_file_offer_rel, build_file_offer_rel_async, stream_file_chunks,
    },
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
pub struct CapabilityState {
    pub ping: bool,
    pub battery: bool,
    pub notifications: bool,
    pub media_control: bool,
    pub find_phone: bool,
    pub file_transfer: bool,
    pub clipboard: bool,
    pub remote_input: bool,
    pub remote_commands: bool,
    pub calls: bool,
    pub sms: bool,
    pub filesystem_mount: bool,
}

impl From<&Capabilities> for CapabilityState {
    fn from(c: &Capabilities) -> Self {
        Self {
            ping: c.ping,
            battery: c.battery,
            notifications: c.notifications,
            media_control: c.media_control,
            find_phone: c.find_phone,
            file_transfer: c.file_transfer,
            clipboard: c.clipboard,
            remote_input: c.remote_input,
            remote_commands: c.remote_commands,
            calls: c.calls,
            sms: c.sms,
            filesystem_mount: c.filesystem_mount,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PeerInfo {
    pub endpoint_id: String,
    pub name: String,
    pub paired_at_unix_ms: u64,
    pub revoked: bool,
    pub active: bool,
    pub connected: bool,
    pub link_kind: String,
    pub capabilities: CapabilityState,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PingResult {
    pub endpoint_id: String,
    pub device_name: String,
    pub rtt_ms: u64,
    pub link_kind: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TransferInfo {
    pub transfer_id: String,
    pub direction: String,
    pub file_name: String,
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub state: String,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

impl From<TransferStatus> for TransferInfo {
    fn from(t: TransferStatus) -> Self {
        Self {
            transfer_id: t.transfer_id,
            direction: t.direction,
            file_name: t.file_name,
            bytes_done: t.bytes_done,
            total_bytes: t.total_bytes,
            state: t.state,
            saved_path: t.saved_path,
            error: t.error,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DesktopMediaInfo {
    pub player_name: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RemoteCommandSpecInfo {
    pub command_id: String,
    pub label: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ContactItem {
    pub display_name: String,
    pub phone_number: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SmsThreadItem {
    pub thread_id: i64,
    pub address: String,
    pub contact_name: String,
    pub snippet: String,
    pub date_ms: i64,
    pub unread_count: u32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SmsMessageEntry {
    pub id: i64,
    pub thread_id: i64,
    pub address: String,
    pub body: String,
    pub date_ms: i64,
    pub outgoing: bool,
    pub read: bool,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum IncomingEvent {
    FindPhone {
        active: bool,
    },
    NotificationReply {
        notif_id: String,
        reply_text: String,
    },
    NotificationDismiss {
        notif_id: String,
    },
    FileReceived {
        file_name: String,
        saved_path: String,
    },
    MediaCommand {
        action: String,
    },
    DesktopMediaUpdated {
        media: DesktopMediaInfo,
    },
    ClipboardUpdated {
        mime_type: String,
        data: Vec<u8>,
    },
    RemoteCommandsUpdated {
        commands: Vec<RemoteCommandSpecInfo>,
    },
    RemoteCommandResult {
        command_id: String,
        ok: bool,
        message: String,
    },
    ContactsRequested,
    SmsThreadsRequested {
        limit: u32,
    },
    SmsMessagesRequested {
        thread_id: i64,
        limit: u32,
    },
    SmsSendRequested {
        request_id: String,
        address: String,
        body: String,
    },
    CallAudioTargetChanged {
        target: String,
    },
    AudioRoutingUpdated {
        media_target: String,
        call_target: String,
        bluetooth_connected: bool,
        a2dp_connected: bool,
    },
    CameraPullRequested {
        rel_path: String,
    },
    SyncChanged,
}

/// Generates a fresh 64-byte identity secret blob for Android Keystore AES encryption.
#[uniffi::export]
pub fn generate_identity_blob() -> Vec<u8> {
    DeviceIdentity::generate().to_secret_blob().to_vec()
}

struct FilePeerStore {
    path: PathBuf,
    active_peer_path: PathBuf,
    devices: std::sync::RwLock<HashMap<String, PairedDevice>>,
    active_peer: std::sync::RwLock<Option<String>>,
}

impl FilePeerStore {
    fn resolve_active_id(
        map: &HashMap<String, PairedDevice>,
        preferred: Option<&str>,
    ) -> Option<String> {
        if let Some(id) = preferred
            && map.get(id).is_some_and(|d| !d.revoked)
        {
            return Some(id.to_string());
        }
        map.values()
            .filter(|d| !d.revoked)
            .max_by_key(|d| d.paired_at_unix_ms)
            .map(|d| d.endpoint_id.clone())
    }

    fn persist_active_id(&self, active_id: Option<&str>) {
        match active_id {
            Some(id) => {
                let _ = fs::write(&self.active_peer_path, id);
            }
            None => {
                let _ = fs::remove_file(&self.active_peer_path);
            }
        }
    }

    fn open(state_dir: &str) -> Result<Self, FfiError> {
        let dir = PathBuf::from(state_dir);
        fs::create_dir_all(&dir).map_err(|e| FfiError::Msg {
            msg: format!("create state dir: {e}"),
        })?;
        let path = dir.join("peers.json");
        let active_peer_path = dir.join("active_peer.txt");
        let map: HashMap<String, PairedDevice> = if path.exists() {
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
        let saved_active = fs::read_to_string(&active_peer_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let resolved_active = Self::resolve_active_id(&map, saved_active.as_deref());
        let store = Self {
            path,
            active_peer_path,
            devices: std::sync::RwLock::new(map),
            active_peer: std::sync::RwLock::new(resolved_active.clone()),
        };
        if resolved_active != saved_active {
            store.persist_active_id(resolved_active.as_deref());
        }
        Ok(store)
    }

    fn persist_locked(&self, map: &HashMap<String, PairedDevice>) -> Result<(), FfiError> {
        let list: Vec<&PairedDevice> = map.values().collect();
        let json = serde_json::to_string_pretty(&list)
            .map_err(|e| FfiError::Msg { msg: e.to_string() })?;
        fs::write(&self.path, json).map_err(|e| FfiError::Msg {
            msg: format!("write peers.json: {e}"),
        })?;
        Ok(())
    }

    fn upsert(&self, device: PairedDevice) -> Result<(), FfiError> {
        let id = device.endpoint_id.clone();
        {
            let mut guard = self.devices.write().expect("peers lock");
            guard.insert(id.clone(), device);
            self.persist_locked(&guard)?;
        }
        *self.active_peer.write().expect("active peer lock") = Some(id.clone());
        self.persist_active_id(Some(&id));
        Ok(())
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

    fn active_peer_id(&self) -> Option<String> {
        let guard = self.devices.read().expect("peers lock");
        let cur = self.active_peer.read().expect("active peer lock").clone();
        Self::resolve_active_id(&guard, cur.as_deref())
    }

    fn active_endpoint_id(&self) -> Option<EndpointId> {
        self.active_peer_id()?.parse::<EndpointId>().ok()
    }

    fn set_active_peer(&self, endpoint_id: &str) -> Result<(), FfiError> {
        let guard = self.devices.read().expect("peers lock");
        let Some(dev) = guard.get(endpoint_id) else {
            return Err(FfiError::Msg {
                msg: format!("unknown peer {endpoint_id}"),
            });
        };
        if dev.revoked {
            return Err(FfiError::Msg {
                msg: format!("peer {endpoint_id} is revoked"),
            });
        }
        *self.active_peer.write().expect("active peer lock") = Some(endpoint_id.to_string());
        self.persist_active_id(Some(endpoint_id));
        Ok(())
    }

    fn revoke(&self, endpoint_id: &str) -> Result<bool, FfiError> {
        let mut guard = self.devices.write().expect("peers lock");
        if let Some(dev) = guard.get_mut(endpoint_id) {
            dev.revoked = true;
            self.persist_locked(&guard)?;
            let mut active = self.active_peer.write().expect("active peer lock");
            if active.as_deref() == Some(endpoint_id) {
                let next = Self::resolve_active_id(&guard, None);
                *active = next.clone();
                self.persist_active_id(next.as_deref());
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn set_capability(&self, endpoint_id: &str, cap: &str, enabled: bool) -> Result<(), FfiError> {
        let mut guard = self.devices.write().expect("peers lock");
        let dev = guard.get_mut(endpoint_id).ok_or_else(|| FfiError::Msg {
            msg: format!("unknown peer {endpoint_id}"),
        })?;
        dev.capabilities
            .set_by_name(cap, enabled)
            .map_err(|_| FfiError::Msg {
                msg: format!("unknown capability {cap}"),
            })?;
        self.persist_locked(&guard)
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

    async fn get_trusted_device(&self, peer: &EndpointId) -> Option<PairedDevice> {
        let id = peer.to_string();
        self.devices
            .read()
            .expect("peers lock")
            .get(&id)
            .filter(|d| !d.revoked)
            .cloned()
    }
}

/// Error returned to the laptop for filesystem requests while the phone has
/// filesystem access switched off for it.
const FS_DISABLED_ERROR: &str =
    "permission denied: filesystem access is disabled for this laptop in the PhoneBridge app";

struct LivePeer {
    link: Arc<dyn Link>,
    generation: u64,
}

struct NodeInner {
    node: Arc<IrohNode>,
    store: Arc<FilePeerStore>,
    downloads_dir: PathBuf,
    sync_db: Arc<std::sync::Mutex<phonebridge_sync::SyncDb>>,
    camera_manifest: Arc<std::sync::Mutex<Vec<ProtoSyncEntry>>>,
    device_name: String,
    peers: RwLock<HashMap<EndpointId, LivePeer>>,
    pending_pings: Mutex<HashMap<u64, oneshot::Sender<Pong>>>,
    transfers: Arc<RwLock<HashMap<String, TransferStatus>>>,
    incoming_rx: Arc<Mutex<HashMap<String, (EndpointId, IncomingFileReceiver)>>>,
    pending_offers: Arc<Mutex<HashMap<String, oneshot::Sender<FileAccept>>>>,
    pending_done: Arc<Mutex<HashMap<String, oneshot::Sender<FileDone>>>>,
    events: std::sync::Mutex<VecDeque<IncomingEvent>>,
    desktop_media: std::sync::RwLock<Option<DesktopMediaInfo>>,
    clipboard_guard: std::sync::Mutex<ClipboardGuard>,
    remote_commands: std::sync::RwLock<Vec<RemoteCommandSpecInfo>>,
    next_msg_id: AtomicU64,
    next_gen: AtomicU64,
}

impl NodeInner {
    fn push_event(&self, ev: IncomingEvent) {
        let mut q = self.events.lock().expect("events lock");
        if q.len() >= 256 {
            q.pop_front();
        }
        q.push_back(ev);
    }

    fn jail_path(&self, rel: &str) -> Result<PathBuf, String> {
        let clean = sanitize_rel_path(rel).map_err(|e| e.to_string())?;
        Ok(jail_join(&self.downloads_dir, &clean))
    }

    fn fs_read_range(&self, rel: &str, offset: u64, length: u64) -> FsReadResponse {
        use std::io::{Read, Seek, SeekFrom};
        let fail = |e: String| FsReadResponse {
            data: vec![],
            eof: true,
            error: e,
        };
        let path = match self.jail_path(rel) {
            Ok(p) => p,
            Err(e) => return fail(e),
        };
        let mut file = match fs::File::open(&path) {
            Ok(f) => f,
            Err(e) => return fail(e.to_string()),
        };
        if let Err(e) = file.seek(SeekFrom::Start(offset)) {
            return fail(e.to_string());
        }
        let want = length.min(256 * 1024) as usize;
        let mut buf = vec![0u8; want];
        // Loop until the buffer is full or EOF: FUSE treats a short reply as end-of-file,
        // so a single short `read()` would silently truncate files on the laptop mount.
        let mut filled = 0usize;
        while filled < want {
            match file.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return fail(e.to_string()),
            }
        }
        buf.truncate(filled);
        FsReadResponse {
            data: buf,
            eof: filled < want,
            error: String::new(),
        }
    }

    fn fs_write_at(&self, rel: &str, offset: u64, data: &[u8]) -> FsWriteResponse {
        use std::io::{Seek, SeekFrom, Write};
        let fail = |e: String| FsWriteResponse {
            ok: false,
            error: e,
        };
        let path = match self.jail_path(rel) {
            Ok(p) => p,
            Err(e) => return fail(e),
        };
        if let Some(parent) = path.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            return fail(e.to_string());
        }
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
        {
            Ok(f) => f,
            Err(e) => return fail(e.to_string()),
        };
        if let Err(e) = file.seek(SeekFrom::Start(offset)) {
            return fail(e.to_string());
        }
        match file.write_all(data) {
            Ok(()) => FsWriteResponse {
                ok: true,
                error: String::new(),
            },
            Err(e) => fail(e.to_string()),
        }
    }

    fn fs_mutate(
        &self,
        kind: i32,
        rel: &str,
        target: &str,
        size: u64,
        mtime_ms: i64,
    ) -> FsMutateResponse {
        // kind: 1=mkdir 2=unlink-to-trash 3=rename 4=rmdir(only if empty)
        //       5=truncate 6=create-file 7=set-times 8=sync-file
        let ok = |error: String| FsMutateResponse {
            ok: error.is_empty(),
            error,
        };
        let trash_move = |root: &Path, p: &Path| -> std::io::Result<()> {
            let trash = root.join(".phonebridge-trash");
            fs::create_dir_all(&trash)?;
            let flat = p
                .strip_prefix(root)
                .unwrap_or(p)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("_");
            let dst = trash.join(format!("{}-{flat}", now_unix_ms()));
            fs::rename(p, &dst)
        };
        let path = match self.jail_path(rel) {
            Ok(p) => p,
            Err(e) => return ok(e),
        };
        // Never delete, rename, or remove the shared root itself.
        if path == self.downloads_dir && matches!(kind, 2..=4) {
            return ok("cannot modify the shared root folder".into());
        }
        match kind {
            1 => match fs::create_dir_all(&path) {
                Ok(()) => ok(String::new()),
                Err(e) => ok(e.to_string()),
            },
            2 => {
                if !path.exists() {
                    return ok("not found".into());
                }
                if path.is_dir() {
                    return ok("is a directory".into());
                }
                match trash_move(&self.downloads_dir, &path) {
                    Ok(()) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            3 => {
                let dest = match self.jail_path(target) {
                    Ok(p) => p,
                    Err(e) => return ok(e),
                };
                if !path.exists() {
                    return ok("not found".into());
                }
                if let Some(parent) = dest.parent()
                    && let Err(e) = fs::create_dir_all(parent)
                {
                    return ok(e.to_string());
                }
                if dest.is_file()
                    && let Err(e) = trash_move(&self.downloads_dir, &dest)
                {
                    return ok(e.to_string());
                }
                match fs::rename(&path, &dest) {
                    Ok(()) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            4 => match fs::remove_dir(&path) {
                Ok(()) => ok(String::new()),
                Err(e) => ok(e.to_string()),
            },
            5 => {
                if let Some(parent) = path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                match fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                    .and_then(|f| f.set_len(size))
                {
                    Ok(()) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            6 => {
                if let Some(parent) = path.parent()
                    && let Err(e) = fs::create_dir_all(parent)
                {
                    return ok(e.to_string());
                }
                match fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                {
                    Ok(_) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            7 => {
                use std::time::{Duration, UNIX_EPOCH};
                let file = match fs::OpenOptions::new().write(true).open(&path) {
                    Ok(f) => f,
                    Err(e) => return ok(e.to_string()),
                };
                let when = UNIX_EPOCH + Duration::from_millis(mtime_ms.max(0) as u64);
                let times = fs::FileTimes::new().set_modified(when);
                match file.set_times(times) {
                    Ok(()) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            8 => {
                let file = match fs::OpenOptions::new().write(true).open(&path) {
                    Ok(f) => f,
                    Err(e) => return ok(e.to_string()),
                };
                match file.sync_all() {
                    Ok(()) => ok(String::new()),
                    Err(e) => ok(e.to_string()),
                }
            }
            _ => ok("unknown FsMutate kind".into()),
        }
    }

    async fn fs_reply(&self, link: &Arc<dyn Link>, reply_to: u64, body: Body) {
        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id,
            reply_to,
            body: Some(body),
        };
        let _ = link.send_envelope(&env).await;
    }

    /// Streams a local file to `link`'s peer (used for sync/camera pulls).
    /// Returns the transfer id immediately; progress is tracked in `transfers`.
    async fn push_file(
        self: &Arc<Self>,
        link: &Arc<dyn Link>,
        file_path: PathBuf,
        rel_path: String,
    ) -> Result<String, String> {
        let transfer_id = format!("tx-{}", now_unix_ms());
        let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let (offer_env, expected_hash, total_bytes, safe_name) = build_file_offer_rel_async(
            transfer_id.clone(),
            file_path.clone(),
            rel_path.clone(),
            msg_id,
        )
        .await
        .map_err(|e| e.to_string())?;
        self.transfers.write().await.insert(
            transfer_id.clone(),
            TransferStatus {
                transfer_id: transfer_id.clone(),
                direction: "send".into(),
                file_name: safe_name,
                bytes_done: 0,
                total_bytes,
                state: "offering".into(),
                saved_path: Some(file_path.display().to_string()),
                error: None,
            },
        );
        let (acc_tx, acc_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        self.pending_offers
            .lock()
            .await
            .insert(transfer_id.clone(), acc_tx);
        self.pending_done
            .lock()
            .await
            .insert(transfer_id.clone(), done_tx);
        if let Err(err) = link.send_envelope(&offer_env).await {
            self.pending_offers.lock().await.remove(&transfer_id);
            self.pending_done.lock().await.remove(&transfer_id);
            return Err(err.to_string());
        }
        let inner = self.clone();
        let link = link.clone();
        let tid = transfer_id.clone();
        tokio::spawn(async move {
            let acc = match tokio::time::timeout(Duration::from_secs(15), acc_rx).await {
                Ok(Ok(a)) => a,
                _ => {
                    inner.pending_offers.lock().await.remove(&tid);
                    inner.pending_done.lock().await.remove(&tid);
                    if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                        st.state = "failed".into();
                        st.error = Some("offer timed out".into());
                    }
                    return;
                }
            };
            if !acc.accepted {
                inner.pending_done.lock().await.remove(&tid);
                if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                    st.state = "rejected".into();
                    st.error = Some(acc.reason);
                }
                return;
            }
            if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                st.state = "sending".into();
                st.bytes_done = acc.resume_offset;
            }
            let transfers = inner.transfers.clone();
            let tid_prog = tid.clone();
            if let Err(err) = stream_file_chunks(
                &*link,
                &tid,
                &file_path,
                acc.resume_offset,
                &inner.next_msg_id,
                move |done| {
                    if let Ok(mut map) = transfers.try_write()
                        && let Some(st) = map.get_mut(&tid_prog)
                    {
                        st.bytes_done = done;
                    }
                },
            )
            .await
            {
                inner.pending_done.lock().await.remove(&tid);
                if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                    st.state = "failed".into();
                    st.error = Some(err.to_string());
                }
                return;
            }
            match tokio::time::timeout(Duration::from_secs(30), done_rx).await {
                Ok(Ok(done)) if done.ok && done.blake3_hash == expected_hash.as_slice() => {
                    if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                        st.bytes_done = total_bytes;
                        st.state = "completed".into();
                    }
                }
                Ok(Ok(done)) => {
                    if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                        st.state = "failed".into();
                        st.error = Some(done.reason);
                    }
                }
                _ => {
                    inner.pending_done.lock().await.remove(&tid);
                    if let Some(st) = inner.transfers.write().await.get_mut(&tid) {
                        st.state = "failed".into();
                        st.error = Some("completion ack timed out".into());
                    }
                }
            }
        });
        Ok(transfer_id)
    }

    async fn accept_loop(self: Arc<Self>) {
        while let Some(res) = self.node.accept_next(&*self.store, None).await {
            match res {
                Ok(AcceptedConnection::Trusted(link)) => {
                    if self.store.active_endpoint_id() != Some(link.remote_id()) {
                        link.close("another laptop is active").await;
                        continue;
                    }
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
        let mut tick = 0u64;
        loop {
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            tick = tick.wrapping_add(1);
            let active_id = self.store.active_endpoint_id();
            let stale: Vec<Arc<dyn Link>> = {
                let mut guard = self.peers.write().await;
                let remove_keys: Vec<EndpointId> = guard
                    .keys()
                    .copied()
                    .filter(|id| Some(*id) != active_id)
                    .collect();
                remove_keys
                    .into_iter()
                    .filter_map(|id| guard.remove(&id).map(|p| p.link))
                    .collect()
            };
            for link in stale {
                link.close("switched active laptop").await;
            }
            let Some(peer_id) = active_id else {
                backoff = 4;
                continue;
            };
            let current_kind = self
                .peers
                .read()
                .await
                .get(&peer_id)
                .filter(|p| p.link.is_alive())
                .map(|p| p.link.kind());
            match current_kind {
                Some(LinkKind::IrohDirect) | Some(LinkKind::IrohRelay) => {
                    backoff = 4;
                    continue;
                }
                Some(LinkKind::BluetoothRfcomm) if !tick.is_multiple_of(4) => continue,
                _ => {}
            }
            if let Ok(Ok(link)) =
                tokio::time::timeout(Duration::from_secs(6), self.node.connect_trusted(peer_id))
                    .await
            {
                if self.store.active_endpoint_id() == Some(peer_id) {
                    self.install_link(link).await;
                    backoff = 2;
                } else {
                    link.close("switched active laptop").await;
                }
            } else {
                backoff = (backoff * 2).min(20);
            }
        }
    }

    async fn install_link(self: &Arc<Self>, link: Arc<dyn Link>) {
        let peer_id = link.remote_id();
        let generation = self.next_gen.fetch_add(1, Ordering::Relaxed);
        let displaced: Vec<Arc<dyn Link>> = {
            let mut guard = self.peers.write().await;
            let mut to_close = Vec::new();
            let other_keys: Vec<EndpointId> =
                guard.keys().copied().filter(|id| *id != peer_id).collect();
            for other in other_keys {
                if let Some(prev) = guard.remove(&other) {
                    to_close.push(prev.link);
                }
            }
            if let Some(prev) = guard.insert(
                peer_id,
                LivePeer {
                    link: link.clone(),
                    generation,
                },
            ) {
                to_close.push(prev.link);
            }
            to_close
        };
        for prev in displaced {
            prev.close("replaced").await;
        }
        let inner = self.clone();
        tokio::spawn(async move {
            inner.reader_loop(peer_id, generation, link).await;
        });
    }

    async fn reader_loop(
        self: Arc<Self>,
        peer_id: EndpointId,
        generation: u64,
        link: Arc<dyn Link>,
    ) {
        while let Ok(env) = link.recv_envelope().await {
            self.dispatch(&link, env).await;
        }
        let peer_gone = {
            let mut guard = self.peers.write().await;
            if guard
                .get(&peer_id)
                .is_some_and(|p| p.generation == generation)
            {
                guard.remove(&peer_id);
                true
            } else {
                false
            }
        };
        if peer_gone {
            self.drop_incoming_for_peer(&peer_id).await;
        }
    }

    /// Drops half-finished incoming transfers from a peer whose link is gone.
    /// The `.part` files stay on disk, so re-sending the same file resumes it.
    async fn drop_incoming_for_peer(&self, peer_id: &EndpointId) {
        let dropped: Vec<String> = {
            let mut rx_map = self.incoming_rx.lock().await;
            let ids: Vec<String> = rx_map
                .iter()
                .filter(|(_, (owner, _))| owner == peer_id)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                rx_map.remove(id);
            }
            ids
        };
        if dropped.is_empty() {
            return;
        }
        let mut transfers = self.transfers.write().await;
        for id in dropped {
            if let Some(st) = transfers.get_mut(&id) {
                st.state = "failed".into();
                st.error = Some("connection lost; send the file again to resume".into());
            }
        }
    }

    async fn dispatch(self: &Arc<Self>, link: &Arc<dyn Link>, env: Envelope) {
        let peer_id = link.remote_id();
        let Some(dev) = self.store.get(&peer_id.to_string()) else {
            link.close("unknown peer").await;
            return;
        };
        if dev.revoked {
            link.close("revoked").await;
            return;
        }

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
            Some(Body::FindPhone(fp)) if dev.capabilities.find_phone => {
                self.push_event(IncomingEvent::FindPhone { active: fp.active });
            }
            Some(Body::NotificationReply(rep)) if dev.capabilities.notifications => {
                self.push_event(IncomingEvent::NotificationReply {
                    notif_id: rep.notif_id,
                    reply_text: rep.reply_text,
                });
            }
            Some(Body::NotificationDismiss(d)) if dev.capabilities.notifications => {
                self.push_event(IncomingEvent::NotificationDismiss {
                    notif_id: d.notif_id,
                });
            }
            Some(Body::MediaCommand(cmd)) if dev.capabilities.media_control => {
                self.push_event(IncomingEvent::MediaCommand { action: cmd.action });
            }
            Some(Body::MediaState(m)) if dev.capabilities.media_control => {
                let info = DesktopMediaInfo {
                    player_name: m.player_name,
                    title: m.title,
                    artist: m.artist,
                    album: m.album,
                    playing: m.playing,
                };
                *self.desktop_media.write().expect("media lock") = Some(info.clone());
                self.push_event(IncomingEvent::DesktopMediaUpdated { media: info });
            }
            Some(Body::ClipboardUpdate(u)) if dev.capabilities.clipboard => {
                let accepted = self
                    .clipboard_guard
                    .lock()
                    .expect("clip guard")
                    .accept_incoming(&u)
                    .map(|(m, d)| (m.to_string(), d.to_vec()));
                if let Some((mime_type, data)) = accepted {
                    self.push_event(IncomingEvent::ClipboardUpdated { mime_type, data });
                }
            }
            Some(Body::RemoteCommandList(list)) => {
                let cmds: Vec<RemoteCommandSpecInfo> = list
                    .commands
                    .into_iter()
                    .map(|c| RemoteCommandSpecInfo {
                        command_id: c.command_id,
                        label: c.label,
                    })
                    .collect();
                *self.remote_commands.write().expect("cmds lock") = cmds.clone();
                self.push_event(IncomingEvent::RemoteCommandsUpdated { commands: cmds });
            }
            Some(Body::RemoteCommandResult(res)) => {
                self.push_event(IncomingEvent::RemoteCommandResult {
                    command_id: res.command_id,
                    ok: res.ok,
                    message: res.message,
                });
            }
            Some(Body::FileOffer(offer)) => {
                let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let cap_ok = if offer.rel_path.is_empty() {
                    dev.capabilities.file_transfer
                } else {
                    dev.capabilities.filesystem_mount
                };
                if !cap_ok {
                    let reject = build_file_accept(
                        msg_id,
                        env.id,
                        offer.transfer_id,
                        false,
                        0,
                        "required capability disabled on phone".into(),
                    );
                    let _ = link.send_envelope(&reject).await;
                    return;
                }
                match IncomingFileReceiver::prepare(&self.downloads_dir, &offer) {
                    Ok((rx, resume_offset)) => {
                        let status = TransferStatus {
                            transfer_id: offer.transfer_id.clone(),
                            direction: "receive".into(),
                            file_name: rx.file_name().to_string(),
                            bytes_done: resume_offset,
                            total_bytes: rx.total_bytes(),
                            state: "receiving".into(),
                            saved_path: None,
                            error: None,
                        };
                        self.transfers
                            .write()
                            .await
                            .insert(offer.transfer_id.clone(), status);
                        self.incoming_rx
                            .lock()
                            .await
                            .insert(offer.transfer_id.clone(), (peer_id, rx));
                        let accept = build_file_accept(
                            msg_id,
                            env.id,
                            offer.transfer_id,
                            true,
                            resume_offset,
                            String::new(),
                        );
                        let _ = link.send_envelope(&accept).await;
                    }
                    Err(err) => {
                        let reject = build_file_accept(
                            msg_id,
                            env.id,
                            offer.transfer_id,
                            false,
                            0,
                            err.to_string(),
                        );
                        let _ = link.send_envelope(&reject).await;
                    }
                }
            }
            Some(Body::FileAccept(acc)) => {
                if let Some(tx) = self.pending_offers.lock().await.remove(&acc.transfer_id) {
                    let _ = tx.send(acc);
                }
            }
            Some(Body::FileChunk(chunk)) => {
                self.handle_file_chunk(link, peer_id, chunk.transfer_id, chunk.offset, &chunk.data)
                    .await;
            }
            Some(Body::FileDone(done)) => {
                if let Some(tx) = self.pending_done.lock().await.remove(&done.transfer_id) {
                    let _ = tx.send(done);
                }
            }
            Some(Body::ContactListRequest(_)) if dev.capabilities.calls || dev.capabilities.sms => {
                self.push_event(IncomingEvent::ContactsRequested);
            }
            Some(Body::SmsThreadsRequest(r)) if dev.capabilities.sms => {
                self.push_event(IncomingEvent::SmsThreadsRequested {
                    limit: r.limit.clamp(1, 100),
                });
            }
            Some(Body::SmsMessagesRequest(r)) if dev.capabilities.sms => {
                self.push_event(IncomingEvent::SmsMessagesRequested {
                    thread_id: r.thread_id,
                    limit: r.limit.clamp(1, 200),
                });
            }
            Some(Body::SmsSendRequest(r)) if dev.capabilities.sms => {
                self.push_event(IncomingEvent::SmsSendRequested {
                    request_id: r.request_id,
                    address: r.address,
                    body: r.body,
                });
            }
            Some(Body::CallAudioRouteRequest(r)) if dev.capabilities.calls => {
                let target = if r.target == CallAudioTarget::Laptop as i32 {
                    "laptop"
                } else {
                    "phone"
                };
                self.push_event(IncomingEvent::CallAudioTargetChanged {
                    target: target.to_string(),
                });
            }
            Some(Body::AudioRoutingState(s)) => {
                let media_target = if s.media_target == CallAudioTarget::Laptop as i32 {
                    "laptop"
                } else {
                    "phone"
                };
                let call_target = if s.call_target == CallAudioTarget::Laptop as i32 {
                    "laptop"
                } else {
                    "phone"
                };
                self.push_event(IncomingEvent::AudioRoutingUpdated {
                    media_target: media_target.to_string(),
                    call_target: call_target.to_string(),
                    bluetooth_connected: s.bluetooth_connected,
                    a2dp_connected: s.a2dp_connected,
                });
            }
            Some(Body::FsListRequest(r)) if dev.capabilities.filesystem_mount => {
                let resp = match self.jail_path(&r.path) {
                    Ok(p) => match fs::read_dir(&p) {
                        Ok(rd) => {
                            let mut entries = Vec::new();
                            for entry in rd.flatten() {
                                let name = entry.file_name().to_string_lossy().to_string();
                                if phonebridge_sync::db::is_skipped_dir(&name) {
                                    continue;
                                }
                                let Ok(meta) = entry.metadata() else { continue };
                                entries.push(FsEntry {
                                    name,
                                    is_dir: meta.is_dir(),
                                    size: meta.len(),
                                    mtime_ms: meta
                                        .modified()
                                        .ok()
                                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                        .map(|d| d.as_millis() as i64)
                                        .unwrap_or(0),
                                });
                            }
                            FsListResponse {
                                entries,
                                error: String::new(),
                            }
                        }
                        Err(e) => FsListResponse {
                            entries: vec![],
                            error: e.to_string(),
                        },
                    },
                    Err(e) => FsListResponse {
                        entries: vec![],
                        error: e,
                    },
                };
                self.fs_reply(link, env.id, Body::FsListResponse(resp))
                    .await;
            }
            Some(Body::FsStatRequest(r)) if dev.capabilities.filesystem_mount => {
                let resp = match self.jail_path(&r.path) {
                    Ok(p) => match fs::metadata(&p) {
                        Ok(meta) => FsStatResponse {
                            exists: true,
                            is_dir: meta.is_dir(),
                            size: meta.len(),
                            mtime_ms: meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0),
                            error: String::new(),
                        },
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => FsStatResponse {
                            exists: false,
                            is_dir: false,
                            size: 0,
                            mtime_ms: 0,
                            error: String::new(),
                        },
                        Err(e) => FsStatResponse {
                            exists: false,
                            is_dir: false,
                            size: 0,
                            mtime_ms: 0,
                            error: e.to_string(),
                        },
                    },
                    Err(e) => FsStatResponse {
                        exists: false,
                        is_dir: false,
                        size: 0,
                        mtime_ms: 0,
                        error: e,
                    },
                };
                self.fs_reply(link, env.id, Body::FsStatResponse(resp))
                    .await;
            }
            Some(Body::FsReadRequest(r)) if dev.capabilities.filesystem_mount => {
                let resp = self.fs_read_range(&r.path, r.offset, r.length);
                self.fs_reply(link, env.id, Body::FsReadResponse(resp))
                    .await;
            }
            Some(Body::FsMutateRequest(r)) if dev.capabilities.filesystem_mount => {
                let resp = self.fs_mutate(r.kind, &r.path, &r.target_path, r.size, r.mtime_ms);
                self.fs_reply(link, env.id, Body::FsMutateResponse(resp))
                    .await;
            }
            Some(Body::FsWriteRequest(r)) if dev.capabilities.filesystem_mount => {
                let resp = self.fs_write_at(&r.path, r.offset, &r.data);
                self.fs_reply(link, env.id, Body::FsWriteResponse(resp))
                    .await;
            }
            Some(Body::FsManifestRequest(r)) if dev.capabilities.filesystem_mount => {
                let entries = if r.root == FsRoot::Camera as i32 {
                    self.camera_manifest
                        .lock()
                        .expect("camera manifest lock")
                        .clone()
                } else {
                    let known = {
                        let db = self.sync_db.lock().expect("sync db lock");
                        db.records().unwrap_or_default()
                    };
                    let root = self.downloads_dir.clone();
                    let scan = tokio::task::spawn_blocking(move || {
                        phonebridge_sync::scan_dir_with_cache(&root, &known)
                    })
                    .await
                    .unwrap_or_else(|e| Err(anyhow::anyhow!("scan task failed: {e}")));
                    match scan {
                        Ok(scan) => {
                            let db = self.sync_db.lock().expect("sync db lock");
                            let _ = db.observe_scan(&scan);
                            match db.records() {
                                Ok(recs) => recs
                                    .into_values()
                                    .map(|rec| ProtoSyncEntry {
                                        rel_path: rec.rel_path,
                                        size: rec.size,
                                        mtime_ms: rec.mtime_ms,
                                        blake3: hex::decode(&rec.blake3).unwrap_or_default(),
                                        vector: rec.vector.into_iter().collect(),
                                        tombstone: rec.tombstone,
                                    })
                                    .collect(),
                                Err(_) => Vec::new(),
                            }
                        }
                        Err(_) => Vec::new(),
                    }
                };
                let resp = FsManifest {
                    root: r.root,
                    entries,
                    error: String::new(),
                };
                self.fs_reply(link, env.id, Body::FsManifest(resp)).await;
            }
            Some(Body::FsPullRequest(r)) if dev.capabilities.filesystem_mount => {
                if r.root == FsRoot::Camera as i32 {
                    self.push_event(IncomingEvent::CameraPullRequested {
                        rel_path: r.rel_path,
                    });
                } else if let Ok(path) = self.jail_path(&r.rel_path)
                    && path.is_file()
                {
                    let me = self.clone();
                    let link2 = link.clone();
                    let rel = if r.save_as.is_empty() {
                        r.rel_path.clone()
                    } else {
                        r.save_as.clone()
                    };
                    tokio::spawn(async move {
                        let _ = me.push_file(&link2, path, rel).await;
                    });
                }
            }
            // Filesystem access is switched off for this peer on the phone: answer at once
            // with a clear error instead of leaving the laptop to time out.
            Some(Body::FsListRequest(_)) => {
                let error = FS_DISABLED_ERROR.to_string();
                self.fs_reply(
                    link,
                    env.id,
                    Body::FsListResponse(FsListResponse {
                        error,
                        ..Default::default()
                    }),
                )
                .await;
            }
            Some(Body::FsStatRequest(_)) => {
                let error = FS_DISABLED_ERROR.to_string();
                self.fs_reply(
                    link,
                    env.id,
                    Body::FsStatResponse(FsStatResponse {
                        error,
                        ..Default::default()
                    }),
                )
                .await;
            }
            Some(Body::FsReadRequest(_)) => {
                let error = FS_DISABLED_ERROR.to_string();
                self.fs_reply(
                    link,
                    env.id,
                    Body::FsReadResponse(FsReadResponse {
                        error,
                        ..Default::default()
                    }),
                )
                .await;
            }
            Some(Body::FsMutateRequest(_)) => {
                let error = FS_DISABLED_ERROR.to_string();
                self.fs_reply(
                    link,
                    env.id,
                    Body::FsMutateResponse(FsMutateResponse { ok: false, error }),
                )
                .await;
            }
            Some(Body::FsWriteRequest(_)) => {
                let error = FS_DISABLED_ERROR.to_string();
                self.fs_reply(
                    link,
                    env.id,
                    Body::FsWriteResponse(FsWriteResponse { ok: false, error }),
                )
                .await;
            }
            Some(Body::FsManifestRequest(r)) => {
                let resp = FsManifest {
                    root: r.root,
                    entries: Vec::new(),
                    error: FS_DISABLED_ERROR.to_string(),
                };
                self.fs_reply(link, env.id, Body::FsManifest(resp)).await;
            }
            _ => {}
        }
    }

    async fn handle_file_chunk(
        &self,
        link: &Arc<dyn Link>,
        peer_id: EndpointId,
        transfer_id: String,
        offset: u64,
        data: &[u8],
    ) {
        let mut rx_map = self.incoming_rx.lock().await;
        let Some((owner, _)) = rx_map.get(&transfer_id) else {
            return;
        };
        if *owner != peer_id {
            return;
        }
        let write_res = {
            let (_, rx) = rx_map.get_mut(&transfer_id).unwrap();
            rx.write_chunk(offset, data)
                .map(|done| (done, rx.total_bytes()))
        };

        match write_res {
            Ok((bytes_done, total_bytes)) => {
                if let Some(st) = self.transfers.write().await.get_mut(&transfer_id) {
                    st.bytes_done = bytes_done;
                }
                if bytes_done == total_bytes {
                    let (_, rx) = rx_map.remove(&transfer_id).unwrap();
                    drop(rx_map);
                    let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                    match rx.finalize_async().await {
                        Ok((saved_path, hash)) => {
                            let file_name = saved_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file")
                                .to_string();
                            let saved_str = saved_path.display().to_string();
                            if let Some(st) = self.transfers.write().await.get_mut(&transfer_id) {
                                st.state = "completed".into();
                                st.saved_path = Some(saved_str.clone());
                            }
                            self.push_event(IncomingEvent::FileReceived {
                                file_name,
                                saved_path: saved_str,
                            });
                            let done_env =
                                build_file_done(msg_id, transfer_id, true, &hash, String::new());
                            let _ = link.send_envelope(&done_env).await;
                        }
                        Err(err) => {
                            if let Some(st) = self.transfers.write().await.get_mut(&transfer_id) {
                                st.state = "failed".into();
                                st.error = Some(err.to_string());
                            }
                            let done_env = build_file_done(
                                msg_id,
                                transfer_id,
                                false,
                                &[0u8; 32],
                                err.to_string(),
                            );
                            let _ = link.send_envelope(&done_env).await;
                        }
                    }
                }
            }
            Err(err) => {
                rx_map.remove(&transfer_id);
                if let Some(st) = self.transfers.write().await.get_mut(&transfer_id) {
                    st.state = "failed".into();
                    st.error = Some(err.to_string());
                }
                let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let done_env =
                    build_file_done(msg_id, transfer_id, false, &[0u8; 32], err.to_string());
                let _ = link.send_envelope(&done_env).await;
            }
        }
    }

    async fn get_or_connect(
        self: &Arc<Self>,
        peer_id: EndpointId,
    ) -> Result<Arc<dyn Link>, FfiError> {
        if let Some(existing) = self
            .peers
            .read()
            .await
            .get(&peer_id)
            .map(|p| p.link.clone())
            .filter(|l| l.is_alive())
        {
            return Ok(existing);
        }
        let fresh: Arc<dyn Link> =
            tokio::time::timeout(Duration::from_secs(8), self.node.connect_trusted(peer_id))
                .await
                .map_err(|_| FfiError::Msg {
                    msg: "connect timeout".into(),
                })?
                .map_err(|e| FfiError::Msg { msg: e.to_string() })?;
        self.install_link(fresh.clone()).await;
        Ok(fresh)
    }

    async fn broadcast_if(&self, pred: impl Fn(&Capabilities) -> bool, body: Body) -> usize {
        let links: Vec<Arc<dyn Link>> = self
            .peers
            .read()
            .await
            .iter()
            .filter(|(id, p)| {
                p.link.is_alive()
                    && self
                        .store
                        .get(&id.to_string())
                        .is_some_and(|d| !d.revoked && pred(&d.capabilities))
            })
            .map(|(_, p)| p.link.clone())
            .collect();

        let mut sent = 0usize;
        for link in links {
            let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let env = Envelope {
                version: PROTOCOL_VERSION,
                id,
                reply_to: 0,
                body: Some(body.clone()),
            };
            if link.send_envelope(&env).await.is_ok() {
                sent += 1;
            }
        }
        sent
    }

    async fn ping_with_recovery(
        self: &Arc<Self>,
        peer_id: EndpointId,
    ) -> Result<PingResult, FfiError> {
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
                match self.get_or_connect(peer_id).await {
                    Ok(l) => l,
                    Err(FfiError::Msg { msg }) => {
                        last_err = msg;
                        continue;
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
                        let fresh: Arc<dyn Link> = fresh;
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
    downloads_dir: PathBuf,
    inner: std::sync::Mutex<Option<Arc<NodeInner>>>,
    online: Arc<AtomicBool>,
}

#[uniffi::export]
impl PhoneBridgeCore {
    #[uniffi::constructor]
    pub fn new(
        secret_blob: Vec<u8>,
        device_name: String,
        state_dir: String,
        downloads_dir: String,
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
            downloads_dir: PathBuf::from(downloads_dir),
            inner: std::sync::Mutex::new(None),
            online: Arc::new(AtomicBool::new(false)),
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
        let downloads_dir = self.downloads_dir.clone();
        let online_flag = self.online.clone();

        let inner = self.rt.block_on(async move {
            let device_id = identity.endpoint_id().to_string();
            let sync_db_path = store
                .path
                .parent()
                .map(|p| p.join("sync.db"))
                .unwrap_or_else(|| PathBuf::from("sync.db"));
            let sync_db = Arc::new(std::sync::Mutex::new(phonebridge_sync::SyncDb::open(
                &sync_db_path,
                &device_id,
            )?));
            let node = Arc::new(IrohNode::bind(identity, name.clone(), DeviceKind::Android).await?);
            let online_node = node.clone();
            tokio::spawn(async move {
                online_node.online().await;
                online_flag.store(true, Ordering::Relaxed);
            });
            let inner = Arc::new(NodeInner {
                node,
                store,
                downloads_dir,
                sync_db,
                camera_manifest: Arc::new(std::sync::Mutex::new(Vec::new())),
                device_name: name,
                peers: RwLock::new(HashMap::new()),
                pending_pings: Mutex::new(HashMap::new()),
                transfers: Arc::new(RwLock::new(HashMap::new())),
                incoming_rx: Arc::new(Mutex::new(HashMap::new())),
                pending_offers: Arc::new(Mutex::new(HashMap::new())),
                pending_done: Arc::new(Mutex::new(HashMap::new())),
                events: std::sync::Mutex::new(VecDeque::new()),
                desktop_media: std::sync::RwLock::new(None),
                clipboard_guard: std::sync::Mutex::new(ClipboardGuard::new(format!(
                    "android-{}",
                    now_unix_ms()
                ))),
                remote_commands: std::sync::RwLock::new(Vec::new()),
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
        Ok(())
    }

    pub fn pair_with_qr(&self, qr_json: String) -> Result<PeerInfo, FfiError> {
        let inner = self.require_inner()?;
        let qr =
            QrPayload::from_json(&qr_json).map_err(|e| FfiError::Msg { msg: e.to_string() })?;

        let (device, link) = self.rt.block_on(async {
            let (mut dev, link) = inner.node.pair_with_qr(&qr).await?;
            if let Some(existing) = inner.store.get(&dev.endpoint_id)
                && !existing.revoked
            {
                dev.capabilities = existing.capabilities;
            }
            inner.store.upsert(dev.clone())?;
            inner.install_link(link.clone()).await;
            Ok::<_, anyhow::Error>((dev, link))
        })?;

        Ok(PeerInfo {
            endpoint_id: device.endpoint_id,
            name: device.name,
            paired_at_unix_ms: device.paired_at_unix_ms,
            revoked: device.revoked,
            active: true,
            connected: link.is_alive(),
            link_kind: format!("{:?}", link.kind()),
            capabilities: CapabilityState::from(&device.capabilities),
        })
    }

    /// Attaches an already-connected Bluetooth RFCOMM socketpair fd (owned by Rust on call),
    /// runs the `Noise_IK` handshake as initiator against `peer_endpoint_id`, and installs the Link.
    pub fn attach_rfcomm_fd(&self, peer_endpoint_id: String, raw_fd: i32) -> Result<(), FfiError> {
        // Take ownership immediately so raw_fd is always closed even if validation fails.
        let std_stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(raw_fd) };
        std_stream
            .set_nonblocking(true)
            .map_err(|e| FfiError::Msg { msg: e.to_string() })?;

        let inner = self.require_inner()?;
        let peer_id: EndpointId = peer_endpoint_id
            .parse()
            .map_err(|e: iroh::KeyParsingError| FfiError::Msg { msg: e.to_string() })?;
        if inner.store.active_endpoint_id() != Some(peer_id) {
            return Err(FfiError::Msg {
                msg: "peer is not the active laptop".into(),
            });
        }
        let dev = inner
            .store
            .get(&peer_endpoint_id)
            .ok_or_else(|| FfiError::Msg {
                msg: "peer not paired".into(),
            })?;
        if dev.revoked {
            return Err(FfiError::Msg {
                msg: "peer is revoked".into(),
            });
        }

        let identity = self.identity.clone();
        self.rt.block_on(async move {
            let stream = tokio::net::UnixStream::from_std(std_stream)
                .map_err(|e| FfiError::Msg { msg: e.to_string() })?;
            let link = tokio::time::timeout(
                Duration::from_secs(10),
                NoiseLink::connect_initiator(
                    stream,
                    &identity,
                    LinkKind::BluetoothRfcomm,
                    peer_id,
                    dev.x25519_pub,
                ),
            )
            .await
            .map_err(|_| FfiError::Msg {
                msg: "Bluetooth RFCOMM Noise_IK handshake timed out".into(),
            })?
            .map_err(|e| FfiError::Msg { msg: e.to_string() })?;

            inner.install_link(Arc::new(link)).await;
            Ok(())
        })
    }

    pub fn ping_peer(&self, endpoint_id: Option<String>) -> Result<PingResult, FfiError> {
        let inner = self.require_inner()?;
        let target = resolve_peer(&inner.store, endpoint_id)?;
        self.rt.block_on(inner.ping_with_recovery(target))
    }

    pub fn report_battery(&self, level: u32, charging: bool) {
        let Ok(inner) = self.require_inner() else {
            return;
        };
        self.rt.block_on(inner.broadcast_if(
            |c| c.battery,
            Body::BatteryStatus(BatteryStatus {
                level: level.min(100),
                charging,
            }),
        ));
    }

    // Signature is part of the UniFFI API used from Kotlin.
    #[allow(clippy::too_many_arguments)]
    pub fn post_notification(
        &self,
        notif_id: String,
        app_name: String,
        title: String,
        text: String,
        posted_at_ms: i64,
        can_reply: bool,
        is_ongoing: bool,
    ) -> bool {
        let Ok(inner) = self.require_inner() else {
            return false;
        };
        let sent = self.rt.block_on(inner.broadcast_if(
            |c| c.notifications,
            Body::NotificationPost(NotificationPost {
                notif_id,
                app_name,
                title,
                text,
                posted_at_ms,
                can_reply,
                is_ongoing,
            }),
        ));
        sent > 0
    }

    pub fn dismiss_notification(&self, notif_id: String) {
        let Ok(inner) = self.require_inner() else {
            return;
        };
        self.rt.block_on(inner.broadcast_if(
            |c| c.notifications,
            Body::NotificationDismiss(NotificationDismiss { notif_id }),
        ));
    }

    // Signature is part of the UniFFI API used from Kotlin.
    #[allow(clippy::too_many_arguments)]
    pub fn send_media_state(
        &self,
        player_name: String,
        title: String,
        artist: String,
        album: String,
        playing: bool,
        position_ms: i64,
        duration_ms: i64,
    ) {
        let Ok(inner) = self.require_inner() else {
            return;
        };
        self.rt.block_on(inner.broadcast_if(
            |c| c.media_control,
            Body::MediaState(MediaState {
                player_name,
                title,
                artist,
                album,
                playing,
                position_ms,
                duration_ms,
            }),
        ));
    }

    pub fn send_media_command(
        &self,
        endpoint_id: Option<String>,
        action: String,
    ) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let target = resolve_peer(&inner.store, endpoint_id)?;
        let dev = inner
            .store
            .get(&target.to_string())
            .ok_or_else(|| FfiError::Msg {
                msg: "peer not paired".into(),
            })?;
        if !dev.capabilities.media_control {
            return Err(FfiError::Msg {
                msg: "media_control capability disabled".into(),
            });
        }
        self.rt.block_on(async {
            let link = inner.get_or_connect(target).await?;
            let id = inner.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let env = Envelope {
                version: PROTOCOL_VERSION,
                id,
                reply_to: 0,
                body: Some(Body::MediaCommand(MediaCommand { action })),
            };
            link.send_envelope(&env)
                .await
                .map_err(|e| FfiError::Msg { msg: e.to_string() })
        })
    }

    pub fn send_file(&self, endpoint_id: Option<String>, path: String) -> Result<String, FfiError> {
        self.send_file_inner(endpoint_id, path, String::new())
    }

    /// Sends `path` with an exact relative destination under the peer's
    /// transfer root (folder sync / camera backup pulls).
    pub fn send_file_with_rel(
        &self,
        endpoint_id: Option<String>,
        path: String,
        rel_path: String,
    ) -> Result<String, FfiError> {
        self.send_file_inner(endpoint_id, path, rel_path)
    }

    fn send_file_inner(
        &self,
        endpoint_id: Option<String>,
        path: String,
        rel_path: String,
    ) -> Result<String, FfiError> {
        let inner = self.require_inner()?;
        let target = resolve_peer(&inner.store, endpoint_id)?;
        let dev = inner
            .store
            .get(&target.to_string())
            .ok_or_else(|| FfiError::Msg {
                msg: "peer not paired".into(),
            })?;
        if dev.revoked {
            return Err(FfiError::Msg {
                msg: "peer is revoked".into(),
            });
        }
        let cap_ok = if rel_path.is_empty() {
            dev.capabilities.file_transfer
        } else {
            dev.capabilities.filesystem_mount
        };
        if !cap_ok {
            return Err(FfiError::Msg {
                msg: "required capability disabled on this device".into(),
            });
        }

        let transfer_id = format!("tx-{}", now_unix_ms());
        let file_path = PathBuf::from(path);
        let msg_id = inner.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let (offer_env, expected_hash, total_bytes, safe_name) =
            build_file_offer_rel(transfer_id.clone(), &file_path, &rel_path, msg_id)
                .map_err(|e| FfiError::Msg { msg: e.to_string() })?;

        let tid_ret = transfer_id.clone();
        self.rt.block_on(async move {
            let link = inner.get_or_connect(target).await?;
            inner.transfers.write().await.insert(
                transfer_id.clone(),
                TransferStatus {
                    transfer_id: transfer_id.clone(),
                    direction: "send".into(),
                    file_name: safe_name,
                    bytes_done: 0,
                    total_bytes,
                    state: "offering".into(),
                    saved_path: Some(file_path.display().to_string()),
                    error: None,
                },
            );

            let (acc_tx, acc_rx) = oneshot::channel();
            let (done_tx, done_rx) = oneshot::channel();
            inner
                .pending_offers
                .lock()
                .await
                .insert(transfer_id.clone(), acc_tx);
            inner
                .pending_done
                .lock()
                .await
                .insert(transfer_id.clone(), done_tx);

            if let Err(err) = link.send_envelope(&offer_env).await {
                inner.pending_offers.lock().await.remove(&transfer_id);
                inner.pending_done.lock().await.remove(&transfer_id);
                return Err(FfiError::Msg {
                    msg: err.to_string(),
                });
            }

            tokio::spawn(async move {
                let acc = match tokio::time::timeout(Duration::from_secs(15), acc_rx).await {
                    Ok(Ok(a)) => a,
                    _ => {
                        inner.pending_offers.lock().await.remove(&transfer_id);
                        inner.pending_done.lock().await.remove(&transfer_id);
                        if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                            st.state = "failed".into();
                            st.error = Some("offer timed out".into());
                        }
                        return;
                    }
                };
                if !acc.accepted {
                    inner.pending_done.lock().await.remove(&transfer_id);
                    if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                        st.state = "rejected".into();
                        st.error = Some(acc.reason);
                    }
                    return;
                }
                if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                    st.state = "sending".into();
                    st.bytes_done = acc.resume_offset;
                }

                let transfers = inner.transfers.clone();
                let tid_prog = transfer_id.clone();
                if let Err(err) = stream_file_chunks(
                    &*link,
                    &transfer_id,
                    &file_path,
                    acc.resume_offset,
                    &inner.next_msg_id,
                    move |done| {
                        if let Ok(mut map) = transfers.try_write()
                            && let Some(st) = map.get_mut(&tid_prog)
                        {
                            st.bytes_done = done;
                        }
                    },
                )
                .await
                {
                    inner.pending_done.lock().await.remove(&transfer_id);
                    if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                        st.state = "failed".into();
                        st.error = Some(err.to_string());
                    }
                    return;
                }

                match tokio::time::timeout(Duration::from_secs(30), done_rx).await {
                    Ok(Ok(done)) if done.ok && done.blake3_hash == expected_hash.as_slice() => {
                        if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                            st.bytes_done = total_bytes;
                            st.state = "completed".into();
                        }
                    }
                    Ok(Ok(done)) => {
                        if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                            st.state = "failed".into();
                            st.error = Some(done.reason);
                        }
                    }
                    _ => {
                        inner.pending_done.lock().await.remove(&transfer_id);
                        if let Some(st) = inner.transfers.write().await.get_mut(&transfer_id) {
                            st.state = "failed".into();
                            st.error = Some("completion ack timed out".into());
                        }
                    }
                }
            });
            Ok(())
        })?;

        Ok(tid_ret)
    }

    /// Stores the latest camera manifest reported by Kotlin (MediaStore scan)
    /// and broadcasts it to peers with the filesystem_mount capability.
    /// JSON format: [{"rel_path": "IMG_1.jpg", "size": 123, "mtime_ms": 456}]
    pub fn report_camera_manifest_json(&self, json: String) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|e| FfiError::Msg { msg: e.to_string() })?;
        let arr = value.as_array().cloned().unwrap_or_default();
        let mut entries = Vec::new();
        for item in arr {
            let Some(rel_path) = item.get("rel_path").and_then(|v| v.as_str()) else {
                continue;
            };
            entries.push(ProtoSyncEntry {
                rel_path: rel_path.to_string(),
                size: item.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
                mtime_ms: item.get("mtime_ms").and_then(|v| v.as_i64()).unwrap_or(0),
                blake3: Vec::new(),
                vector: std::collections::HashMap::new(),
                tombstone: false,
            });
        }
        *inner.camera_manifest.lock().expect("camera manifest lock") = entries.clone();
        self.rt.block_on(inner.broadcast_if(
            |c| c.filesystem_mount,
            Body::FsManifest(FsManifest {
                root: FsRoot::Camera as i32,
                entries,
                error: String::new(),
            }),
        ));
        Ok(())
    }

    /// Notifies peers that the local sync folder changed (watcher callback).
    pub fn notify_sync_changed(&self) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        self.rt.block_on(
            inner.broadcast_if(|c| c.filesystem_mount, Body::SyncChanged(SyncChanged {})),
        );
        Ok(())
    }

    pub fn list_transfers(&self) -> Vec<TransferInfo> {
        let Ok(inner) = self.require_inner() else {
            return Vec::new();
        };
        self.rt.block_on(async {
            inner
                .transfers
                .read()
                .await
                .values()
                .cloned()
                .map(TransferInfo::from)
                .collect()
        })
    }

    pub fn drain_events(&self) -> Vec<IncomingEvent> {
        let Ok(inner) = self.require_inner() else {
            return Vec::new();
        };
        let mut q = inner.events.lock().expect("events lock");
        q.drain(..).collect()
    }

    pub fn desktop_media(&self) -> Option<DesktopMediaInfo> {
        let Ok(inner) = self.require_inner() else {
            return None;
        };
        inner.desktop_media.read().expect("media lock").clone()
    }

    pub fn send_clipboard(&self, mime_type: String, data: Vec<u8>, sensitive: bool) -> bool {
        let Ok(inner) = self.require_inner() else {
            return false;
        };
        let update = inner
            .clipboard_guard
            .lock()
            .expect("clip guard")
            .prepare_outgoing(&mime_type, &data, sensitive);
        let Some(update) = update else {
            return false;
        };
        self.rt
            .block_on(inner.broadcast_if(|c| c.clipboard, Body::ClipboardUpdate(update)));
        true
    }

    pub fn send_pointer_move(&self, endpoint_id: Option<String>, dx: f64, dy: f64) {
        self.send_input_if(
            endpoint_id,
            Body::PointerEvent(PointerEvent {
                kind: PointerEventKind::MoveRel as i32,
                dx,
                dy,
                button: 0,
                pressed: false,
                delta: 0.0,
            }),
        );
    }

    pub fn send_pointer_button(&self, endpoint_id: Option<String>, button: u32, pressed: bool) {
        self.send_input_if(
            endpoint_id,
            Body::PointerEvent(PointerEvent {
                kind: PointerEventKind::Button as i32,
                dx: 0.0,
                dy: 0.0,
                button,
                pressed,
                delta: 0.0,
            }),
        );
    }

    pub fn send_pointer_scroll(&self, endpoint_id: Option<String>, vertical: bool, delta: f64) {
        self.send_input_if(
            endpoint_id,
            Body::PointerEvent(PointerEvent {
                kind: if vertical {
                    PointerEventKind::AxisVertical as i32
                } else {
                    PointerEventKind::AxisHorizontal as i32
                },
                dx: 0.0,
                dy: 0.0,
                button: 0,
                pressed: false,
                delta,
            }),
        );
    }

    pub fn send_pointer_swipe_three(&self, endpoint_id: Option<String>, dx: f64, dy: f64) {
        self.send_input_if(
            endpoint_id,
            Body::PointerEvent(PointerEvent {
                kind: PointerEventKind::SwipeThree as i32,
                dx,
                dy,
                button: 0,
                pressed: false,
                delta: 0.0,
            }),
        );
    }

    pub fn send_key_linux(&self, endpoint_id: Option<String>, keycode: u32, pressed: bool) {
        self.send_input_if(
            endpoint_id,
            Body::KeyEvent(KeyEvent {
                kind: KeyEventKind::KeyLinux as i32,
                keycode,
                pressed,
                text: String::new(),
            }),
        );
    }

    pub fn send_key_text(&self, endpoint_id: Option<String>, text: String) {
        if text.is_empty() {
            return;
        }
        self.send_input_if(
            endpoint_id,
            Body::KeyEvent(KeyEvent {
                kind: KeyEventKind::Utf8Text as i32,
                keycode: 0,
                pressed: false,
                text,
            }),
        );
    }

    pub fn release_all_input(&self, endpoint_id: Option<String>) {
        self.send_input_if(
            endpoint_id,
            Body::KeyEvent(KeyEvent {
                kind: KeyEventKind::ReleaseAll as i32,
                keycode: 0,
                pressed: false,
                text: String::new(),
            }),
        );
    }

    pub fn list_remote_commands(&self) -> Vec<RemoteCommandSpecInfo> {
        let Ok(inner) = self.require_inner() else {
            return Vec::new();
        };
        inner.remote_commands.read().expect("cmds lock").clone()
    }

    pub fn run_remote_command(
        &self,
        endpoint_id: Option<String>,
        command_id: String,
    ) -> Result<(), FfiError> {
        if !is_valid_command_id(&command_id) {
            return Err(FfiError::Msg {
                msg: "invalid command id".into(),
            });
        }
        let inner = self.require_inner()?;
        let target = resolve_peer(&inner.store, endpoint_id)?;
        let dev = inner
            .store
            .get(&target.to_string())
            .ok_or_else(|| FfiError::Msg {
                msg: "peer not paired".into(),
            })?;
        if !dev.capabilities.remote_commands {
            return Err(FfiError::Msg {
                msg: "remote_commands capability disabled".into(),
            });
        }
        self.rt.block_on(async {
            let link = inner.get_or_connect(target).await?;
            let id = inner.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let env = Envelope {
                version: PROTOCOL_VERSION,
                id,
                reply_to: 0,
                body: Some(Body::RemoteCommandExec(RemoteCommandExec { command_id })),
            };
            link.send_envelope(&env)
                .await
                .map_err(|e| FfiError::Msg { msg: e.to_string() })
        })
    }

    pub fn set_capability(
        &self,
        endpoint_id: String,
        capability: String,
        enabled: bool,
    ) -> Result<(), FfiError> {
        self.store
            .set_capability(&endpoint_id, &capability, enabled)?;
        if capability == "remote_commands" && enabled {
            let _ = self.run_remote_command(Some(endpoint_id), "__list__".into());
        }
        Ok(())
    }

    pub fn send_contacts(&self, contacts: Vec<ContactItem>) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let entries: Vec<ContactEntry> = contacts
            .into_iter()
            .filter_map(|c| {
                let num = sanitize_dial_number(&c.phone_number).ok()?;
                let name = sanitize_desktop_text(&c.display_name, &num);
                Some(ContactEntry {
                    display_name: name,
                    phone_number: num,
                })
            })
            .collect();

        const BATCH_SIZE: usize = 100;
        let total = entries.len();
        self.rt.block_on(async move {
            if total == 0 {
                inner
                    .broadcast_if(
                        |c| c.calls || c.sms,
                        Body::ContactList(ContactList {
                            contacts: Vec::new(),
                            clear_existing: true,
                            has_more: false,
                        }),
                    )
                    .await;
                return Ok(());
            }
            let chunks = total.div_ceil(BATCH_SIZE);
            for (idx, chunk) in entries.chunks(BATCH_SIZE).enumerate() {
                inner
                    .broadcast_if(
                        |c| c.calls || c.sms,
                        Body::ContactList(ContactList {
                            contacts: chunk.to_vec(),
                            clear_existing: idx == 0,
                            has_more: idx + 1 < chunks,
                        }),
                    )
                    .await;
            }
            Ok(())
        })
    }

    pub fn send_sms_threads(&self, threads: Vec<SmsThreadItem>) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let items: Vec<SmsThreadSummary> = threads
            .into_iter()
            .take(100)
            .map(|t| SmsThreadSummary {
                thread_id: t.thread_id,
                address: t.address,
                contact_name: sanitize_desktop_text(&t.contact_name, ""),
                snippet: t.snippet,
                date_ms: t.date_ms,
                unread_count: t.unread_count,
            })
            .collect();
        self.rt.block_on(async move {
            inner
                .broadcast_if(
                    |c| c.sms,
                    Body::SmsThreadsResponse(SmsThreadsResponse { threads: items }),
                )
                .await;
            Ok(())
        })
    }

    pub fn send_sms_messages(
        &self,
        thread_id: i64,
        messages: Vec<SmsMessageEntry>,
    ) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let items: Vec<SmsMessageItem> = messages
            .into_iter()
            .take(200)
            .map(|m| SmsMessageItem {
                id: m.id,
                thread_id: m.thread_id,
                address: m.address,
                body: m.body,
                date_ms: m.date_ms,
                outgoing: m.outgoing,
                read: m.read,
            })
            .collect();
        self.rt.block_on(async move {
            inner
                .broadcast_if(
                    |c| c.sms,
                    Body::SmsMessagesResponse(SmsMessagesResponse {
                        thread_id,
                        messages: items,
                    }),
                )
                .await;
            Ok(())
        })
    }

    pub fn set_audio_routing(
        &self,
        endpoint_id: Option<String>,
        stream: String,
        target: String,
    ) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        let peer_id = resolve_peer(&inner.store, endpoint_id)?;
        let dev = inner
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
        let wire_stream = match stream.as_str() {
            "media" => {
                if !dev.capabilities.media_control && !dev.capabilities.calls {
                    return Err(FfiError::Msg {
                        msg: "media_control capability disabled".into(),
                    });
                }
                AudioStreamKind::Media
            }
            "call" => {
                if !dev.capabilities.calls {
                    return Err(FfiError::Msg {
                        msg: "calls capability disabled (enable Calls in Devices)".into(),
                    });
                }
                AudioStreamKind::Call
            }
            _ => {
                return Err(FfiError::Msg {
                    msg: "stream must be 'media' or 'call'".into(),
                });
            }
        };
        let wire_target = if target == "laptop" {
            CallAudioTarget::Laptop
        } else {
            CallAudioTarget::Phone
        };
        self.rt.block_on(async {
            let link = inner.get_or_connect(peer_id).await?;
            let id = inner.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let env = Envelope {
                version: PROTOCOL_VERSION,
                id,
                reply_to: 0,
                body: Some(Body::AudioRoutingSetRequest(AudioRoutingSetRequest {
                    stream: wire_stream as i32,
                    target: wire_target as i32,
                })),
            };
            link.send_envelope(&env)
                .await
                .map_err(|e| FfiError::Msg { msg: e.to_string() })
        })
    }

    pub fn send_sms_result(
        &self,
        request_id: String,
        ok: bool,
        message: String,
    ) -> Result<(), FfiError> {
        let inner = self.require_inner()?;
        self.rt.block_on(async move {
            inner
                .broadcast_if(
                    |c| c.sms,
                    Body::SmsSendResult(SmsSendResult {
                        request_id,
                        ok,
                        message,
                    }),
                )
                .await;
            Ok(())
        })
    }

    pub fn active_peer(&self) -> Option<String> {
        self.store.active_peer_id()
    }

    pub fn set_active_peer(&self, endpoint_id: String) -> Result<(), FfiError> {
        self.store.set_active_peer(&endpoint_id)?;
        let target: EndpointId = endpoint_id
            .parse()
            .map_err(|e: iroh::KeyParsingError| FfiError::Msg { msg: e.to_string() })?;
        if let Some(inner) = self.inner.lock().expect("inner lock").clone() {
            *inner.remote_commands.write().expect("cmds lock") = Vec::new();
            let target_id_str = endpoint_id.clone();
            let rt_inner = inner.clone();
            self.rt.block_on(async move {
                let to_close: Vec<Arc<dyn Link>> = {
                    let mut guard = rt_inner.peers.write().await;
                    let other_keys: Vec<EndpointId> =
                        guard.keys().copied().filter(|id| *id != target).collect();
                    other_keys
                        .into_iter()
                        .filter_map(|id| guard.remove(&id).map(|p| p.link))
                        .collect()
                };
                for link in to_close {
                    link.close("switched active laptop").await;
                }
            });
            let bg = inner;
            self.rt.spawn(async move {
                if let Ok(link) = bg.get_or_connect(target).await
                    && bg
                        .store
                        .get(&target_id_str)
                        .is_some_and(|d| d.capabilities.remote_commands)
                {
                    let id = bg.next_msg_id.fetch_add(1, Ordering::Relaxed);
                    let env = Envelope {
                        version: PROTOCOL_VERSION,
                        id,
                        reply_to: 0,
                        body: Some(Body::RemoteCommandExec(RemoteCommandExec {
                            command_id: "__list__".into(),
                        })),
                    };
                    let _ = link.send_envelope(&env).await;
                }
            });
        }
        Ok(())
    }

    pub fn list_peers(&self) -> Vec<PeerInfo> {
        let maybe_inner = self.inner.lock().expect("inner lock").clone();
        let active_id = self.store.active_peer_id();
        let mut devs = self.store.list();
        devs.sort_by(|a, b| {
            let a_act = active_id.as_deref() == Some(a.endpoint_id.as_str());
            let b_act = active_id.as_deref() == Some(b.endpoint_id.as_str());
            b_act
                .cmp(&a_act)
                .then(a.revoked.cmp(&b.revoked))
                .then(b.paired_at_unix_ms.cmp(&a.paired_at_unix_ms))
                .then(a.endpoint_id.cmp(&b.endpoint_id))
        });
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
                    let is_active = active_id.as_deref() == Some(d.endpoint_id.as_str());
                    PeerInfo {
                        endpoint_id: d.endpoint_id,
                        name: d.name,
                        paired_at_unix_ms: d.paired_at_unix_ms,
                        revoked: d.revoked,
                        active: is_active,
                        connected: live.is_some(),
                        link_kind: live
                            .map(|p| format!("{:?}", p.link.kind()))
                            .unwrap_or_else(|| "Offline".into()),
                        capabilities: CapabilityState::from(&d.capabilities),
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
        if let Some(inner) = self.inner.lock().expect("inner lock").clone()
            && let Ok(parsed) = endpoint_id.parse::<EndpointId>()
        {
            self.rt.block_on(async move {
                let removed = inner.peers.write().await.remove(&parsed);
                if let Some(live) = removed {
                    live.link.close("revoked").await;
                }
            });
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

impl PhoneBridgeCore {
    fn require_inner(&self) -> Result<Arc<NodeInner>, FfiError> {
        self.inner
            .lock()
            .expect("inner lock")
            .clone()
            .ok_or_else(|| FfiError::Msg {
                msg: "core not started".into(),
            })
    }

    fn send_input_if(&self, endpoint_id: Option<String>, body: Body) {
        let Ok(inner) = self.require_inner() else {
            return;
        };
        let Ok(target) = resolve_peer(&inner.store, endpoint_id) else {
            return;
        };
        let Some(dev) = inner.store.get(&target.to_string()) else {
            return;
        };
        if dev.revoked || !dev.capabilities.remote_input {
            return;
        }
        self.rt.block_on(async {
            let maybe_link = inner
                .peers
                .read()
                .await
                .get(&target)
                .filter(|p| p.link.is_alive())
                .map(|p| p.link.clone());
            if let Some(link) = maybe_link {
                let id = inner.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let env = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: 0,
                    body: Some(body),
                };
                let _ = link.send_envelope(&env).await;
            }
        });
    }
}

fn resolve_peer(store: &FilePeerStore, explicit: Option<String>) -> Result<EndpointId, FfiError> {
    match explicit {
        Some(id) => id
            .parse::<EndpointId>()
            .map_err(|e| FfiError::Msg { msg: e.to_string() }),
        None => store.active_endpoint_id().ok_or_else(|| FfiError::Msg {
            msg: "no active paired devices".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phonebridge_core::DeviceIdentity;

    fn make_device(id: EndpointId, name: &str, paired_at: u64) -> PairedDevice {
        PairedDevice {
            endpoint_id: id.to_string(),
            name: name.into(),
            kind: DeviceKind::Linux.into(),
            x25519_pub: [0u8; 32],
            paired_at_unix_ms: paired_at,
            revoked: false,
            capabilities: Capabilities::default(),
        }
    }

    #[test]
    fn single_active_peer_selection_persists_and_resolves() {
        let dir = std::env::temp_dir().join(format!("pb-ffi-test-{}", now_unix_ms()));
        let store = FilePeerStore::open(dir.to_str().unwrap()).unwrap();

        let a = DeviceIdentity::generate().endpoint_id();
        let b = DeviceIdentity::generate().endpoint_id();
        store.upsert(make_device(a, "Laptop A", 100)).unwrap();
        assert_eq!(store.active_endpoint_id(), Some(a));

        // Pairing a second laptop switches active to B; resolve_peer(None) picks B.
        store.upsert(make_device(b, "Laptop B", 200)).unwrap();
        assert_eq!(store.active_endpoint_id(), Some(b));
        assert_eq!(resolve_peer(&store, None).unwrap(), b);

        // User can switch back to A, and it persists across reopen.
        store.set_active_peer(&a.to_string()).unwrap();
        drop(store);
        let reopened = FilePeerStore::open(dir.to_str().unwrap()).unwrap();
        assert_eq!(reopened.active_endpoint_id(), Some(a));
        assert_eq!(resolve_peer(&reopened, None).unwrap(), a);

        // Revoking active A falls back to B.
        assert!(reopened.revoke(&a.to_string()).unwrap());
        assert_eq!(reopened.active_endpoint_id(), Some(b));

        let _ = fs::remove_dir_all(dir);
    }
}
