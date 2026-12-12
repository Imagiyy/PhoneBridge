//! Core daemon state, iroh link supervision, Phase 2 services, and Unix socket IPC server.

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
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
    clipboard::ClipboardGuard,
    ipc::{ActivityEntry, DeviceStatus, IpcRequest, IpcResponse, MediaSummary, PeerBattery},
    iroh_link::AcceptedConnection,
    pairing::now_unix_ms,
    proto::{
        AndroidAppListRequest, Body, FileAccept, FileDone, FindPhone, MediaCommand, MediaState,
        NotificationDismiss, NotificationReply, Ping, Pong, RemoteCommandList,
        RemoteCommandResult,
    },
    transfer::{
        IncomingFileReceiver, TransferStatus, build_file_accept, build_file_done, build_file_offer,
        stream_file_chunks,
    },
};
use qrcode::{Color, QrCode};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{Mutex, RwLock, oneshot},
};
use tracing::{info, warn};
use zbus::Connection as DbusConnection;

use crate::{
    clipboard_wayland::{LocalClipboardClip, WaylandClipboardHandle, spawn_wayland_clipboard},
    commands::CommandRegistry,
    input_wayland::{VirtualInputHandle, spawn_virtual_input},
    mirror::{MirrorManager, discover_v4l2_sinks, v4l2_setup_help_message},
    mpris,
    notifications::{DesktopNotifEvent, NotificationBridge},
    store::DeviceStore,
};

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
    downloads_dir: PathBuf,
    dbus: Option<DbusConnection>,
    notifications: Option<Arc<NotificationBridge>>,
    clipboard_handle: Option<WaylandClipboardHandle>,
    clipboard_guard: Arc<Mutex<ClipboardGuard>>,
    virtual_input: Option<VirtualInputHandle>,
    commands: Arc<CommandRegistry>,
    mirror: Arc<MirrorManager>,
    pairing_session: Mutex<Option<PairingSession>>,
    peers: RwLock<HashMap<EndpointId, LivePeer>>,
    pending_pings: Mutex<HashMap<u64, oneshot::Sender<Pong>>>,
    peer_battery: RwLock<HashMap<EndpointId, PeerBattery>>,
    phone_media: RwLock<HashMap<EndpointId, MediaSummary>>,
    last_rtt_ms: RwLock<HashMap<EndpointId, u64>>,
    last_seen: RwLock<HashMap<EndpointId, u64>>,
    recent_activity: RwLock<Vec<ActivityEntry>>,
    transfers: Arc<RwLock<HashMap<String, TransferStatus>>>,
    incoming_rx: Arc<Mutex<HashMap<String, (EndpointId, IncomingFileReceiver)>>>,
    pending_offers: Arc<Mutex<HashMap<String, oneshot::Sender<FileAccept>>>>,
    pending_done: Arc<Mutex<HashMap<String, oneshot::Sender<FileDone>>>>,
    last_input_denied: Mutex<Option<Instant>>,
    next_msg_id: AtomicU64,
    next_link_gen: AtomicU64,
}

impl DaemonState {
    /// Initializes the daemon state, D-Bus bridges, and binds the `iroh` endpoint.
    pub async fn new(
        identity: DeviceIdentity,
        device_name: String,
        store: Arc<DeviceStore>,
        downloads_dir: PathBuf,
        state_dir: PathBuf,
    ) -> Result<(
        Arc<Self>,
        Option<tokio::sync::mpsc::UnboundedReceiver<DesktopNotifEvent>>,
        Option<tokio::sync::mpsc::UnboundedReceiver<LocalClipboardClip>>,
    )> {
        let node = Arc::new(
            IrohNode::bind(identity.clone(), device_name.clone(), DeviceKind::Linux).await?,
        );
        node.online().await;
        info!(endpoint_id = %node.endpoint_id().fmt_short(), "iroh endpoint online");

        let dbus = DbusConnection::session().await.ok();
        let (notifications, notif_rx) = match NotificationBridge::connect().await {
            Ok((bridge, rx)) => (Some(bridge), Some(rx)),
            Err(err) => {
                warn!("desktop notification bridge unavailable: {err}");
                (None, None)
            }
        };
        let (clipboard_handle, clip_rx) = match spawn_wayland_clipboard() {
            Some((handle, rx)) => (Some(handle), Some(rx)),
            None => (None, None),
        };
        let virtual_input = spawn_virtual_input();
        let commands = Arc::new(CommandRegistry::load_default_location());
        let mirror = Arc::new(MirrorManager::new(&state_dir));
        let origin_id = format!("linux-{}", now_unix_ms());

        let state = Arc::new(Self {
            identity,
            device_name,
            node,
            store,
            downloads_dir,
            dbus,
            notifications,
            clipboard_handle,
            clipboard_guard: Arc::new(Mutex::new(ClipboardGuard::new(origin_id))),
            virtual_input,
            commands,
            mirror,
            pairing_session: Mutex::new(None),
            peers: RwLock::new(HashMap::new()),
            pending_pings: Mutex::new(HashMap::new()),
            peer_battery: RwLock::new(HashMap::new()),
            phone_media: RwLock::new(HashMap::new()),
            last_rtt_ms: RwLock::new(HashMap::new()),
            last_seen: RwLock::new(HashMap::new()),
            recent_activity: RwLock::new(Vec::new()),
            transfers: Arc::new(RwLock::new(HashMap::new())),
            incoming_rx: Arc::new(Mutex::new(HashMap::new())),
            pending_offers: Arc::new(Mutex::new(HashMap::new())),
            pending_done: Arc::new(Mutex::new(HashMap::new())),
            last_input_denied: Mutex::new(None),
            next_msg_id: AtomicU64::new(1),
            next_link_gen: AtomicU64::new(1),
        });

        Ok((state, notif_rx, clip_rx))
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.node.endpoint_id()
    }

    async fn record_activity(&self, kind: &str, summary: String) {
        let mut items = self.recent_activity.write().await;
        items.insert(
            0,
            ActivityEntry {
                timestamp_ms: now_unix_ms(),
                kind: kind.to_string(),
                summary,
            },
        );
        if items.len() > 30 {
            items.truncate(30);
        }
    }

    /// Runs the accept loop, reconnect loop, D-Bus watchers, and Unix socket IPC server.
    pub async fn run(
        self: Arc<Self>,
        sock_path: &Path,
        notif_rx: Option<tokio::sync::mpsc::UnboundedReceiver<DesktopNotifEvent>>,
        clip_rx: Option<tokio::sync::mpsc::UnboundedReceiver<LocalClipboardClip>>,
    ) -> Result<()> {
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

        if let Some(rx) = notif_rx {
            let notif_state = self.clone();
            tokio::spawn(async move { notif_state.notif_event_loop(rx).await });
        }

        let mpris_state = self.clone();
        tokio::spawn(async move { mpris_state.mpris_sync_loop().await });

        if let Some(rx) = clip_rx {
            let clip_state = self.clone();
            tokio::spawn(async move { clip_state.clipboard_event_loop(rx).await });
        }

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

    async fn notif_event_loop(
        self: Arc<Self>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<DesktopNotifEvent>,
    ) {
        while let Some(ev) = rx.recv().await {
            match ev {
                DesktopNotifEvent::Replied {
                    endpoint_id,
                    notif_id,
                    reply_text,
                } => {
                    if let Ok(peer_id) = endpoint_id.parse::<EndpointId>() {
                        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                        let env = Envelope {
                            version: PROTOCOL_VERSION,
                            id,
                            reply_to: 0,
                            body: Some(Body::NotificationReply(NotificationReply {
                                notif_id,
                                reply_text,
                            })),
                        };
                        let _ = self.send_to_live_peer(&peer_id, &env).await;
                    }
                }
                DesktopNotifEvent::Dismissed {
                    endpoint_id,
                    notif_id,
                } => {
                    if let Ok(peer_id) = endpoint_id.parse::<EndpointId>() {
                        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                        let env = Envelope {
                            version: PROTOCOL_VERSION,
                            id,
                            reply_to: 0,
                            body: Some(Body::NotificationDismiss(NotificationDismiss { notif_id })),
                        };
                        let _ = self.send_to_live_peer(&peer_id, &env).await;
                    }
                }
            }
        }
    }

    async fn mpris_sync_loop(self: Arc<Self>) {
        let mut last_sig: Option<(String, String, bool)> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let Some(ref dbus) = self.dbus else {
                continue;
            };
            let Some(media) = mpris::get_desktop_media(dbus).await else {
                continue;
            };
            let sig = (
                media.player_name.clone(),
                media.title.clone(),
                media.playing,
            );
            if last_sig.as_ref() == Some(&sig) {
                continue;
            }
            last_sig = Some(sig);

            let peers: Vec<Arc<IrohLink>> = self
                .peers
                .read()
                .await
                .values()
                .filter(|p| p.link.is_alive())
                .map(|p| p.link.clone())
                .collect();
            for link in peers {
                let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let env = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: 0,
                    body: Some(Body::MediaState(MediaState {
                        player_name: media.player_name.clone(),
                        title: media.title.clone(),
                        artist: media.artist.clone(),
                        album: media.album.clone(),
                        playing: media.playing,
                        position_ms: media.position_ms,
                        duration_ms: media.duration_ms,
                    })),
                };
                let _ = link.send_envelope(&env).await;
            }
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
                if let Ok(Ok(link)) =
                    tokio::time::timeout(Duration::from_secs(6), self.node.connect_trusted(peer_id))
                        .await
                {
                    info!(peer = %peer_id.fmt_short(), "reconnected to paired peer");
                    self.install_link(link).await;
                    backoff_secs = 2;
                }
            }
            backoff_secs = if any_disconnected {
                (backoff_secs * 2).min(20)
            } else {
                4
            };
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
        self.last_seen.write().await.insert(peer_id, now_unix_ms());
        if let Some(rtt) = link.rtt_ms() {
            self.last_rtt_ms.write().await.insert(peer_id, rtt);
        }

        let state = self.clone();
        let cmd_state = self.clone();
        tokio::spawn(async move {
            let dev = cmd_state.store.get(&peer_id.to_string()).ok().flatten();
            if dev.as_ref().is_some_and(|d| d.capabilities.remote_commands) {
                cmd_state.push_command_list(&peer_id).await;
            }
            if dev.as_ref().is_some_and(|d| d.capabilities.screen_mirror) {
                cmd_state.request_android_apps(&peer_id).await;
            }
        });
        tokio::spawn(async move {
            state.reader_loop(peer_id, generation, link).await;
        });
    }

    async fn push_command_list(&self, peer_id: &EndpointId) {
        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id,
            reply_to: 0,
            body: Some(Body::RemoteCommandList(RemoteCommandList {
                commands: self.commands.wire_specs(),
            })),
        };
        let _ = self.send_to_live_peer(peer_id, &env).await;
    }

    async fn request_android_apps(&self, peer_id: &EndpointId) {
        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id,
            reply_to: 0,
            body: Some(Body::AndroidAppListRequest(AndroidAppListRequest {})),
        };
        let _ = self.send_to_live_peer(peer_id, &env).await;
    }

    async fn clipboard_event_loop(
        self: Arc<Self>,
        mut rx: tokio::sync::mpsc::UnboundedReceiver<LocalClipboardClip>,
    ) {
        while let Some(clip) = rx.recv().await {
            let update = {
                let mut guard = self.clipboard_guard.lock().await;
                guard.prepare_outgoing(&clip.mime_type, &clip.data, clip.sensitive)
            };
            let Some(update) = update else {
                continue;
            };
            self.broadcast_clipboard(update).await;
        }
    }

    async fn broadcast_clipboard(&self, update: phonebridge_core::proto::ClipboardUpdate) {
        let Ok(devs) = self.store.list() else {
            return;
        };
        for dev in devs {
            if dev.revoked || !dev.capabilities.clipboard {
                continue;
            }
            let Ok(peer_id) = dev.parsed_endpoint_id() else {
                continue;
            };
            let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
            let env = Envelope {
                version: PROTOCOL_VERSION,
                id,
                reply_to: 0,
                body: Some(Body::ClipboardUpdate(update.clone())),
            };
            let _ = self.send_to_live_peer(&peer_id, &env).await;
        }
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
        if let Some(ref input) = self.virtual_input {
            input.release_all();
        }
        let mut guard = self.peers.write().await;
        if guard.get(&peer_id).is_some_and(|p| p.generation == generation) {
            guard.remove(&peer_id);
        }
    }

    async fn send_to_live_peer(&self, peer_id: &EndpointId, env: &Envelope) -> Result<()> {
        let link = self
            .peers
            .read()
            .await
            .get(peer_id)
            .filter(|p| p.link.is_alive())
            .map(|p| p.link.clone())
            .ok_or_else(|| anyhow::anyhow!("peer offline"))?;
        link.send_envelope(env).await?;
        Ok(())
    }

    async fn notify_input_disabled(&self, link: &Arc<IrohLink>) {
        let now = Instant::now();
        {
            let mut last = self.last_input_denied.lock().await;
            if let Some(prev) = *last {
                if now.duration_since(prev) < Duration::from_secs(3) {
                    return;
                }
            }
            *last = Some(now);
        }
        info!("ignored remote input event because remote_input capability is OFF on this PC");
        let id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id,
            reply_to: 0,
            body: Some(Body::RemoteCommandResult(RemoteCommandResult {
                command_id: "remote_input".into(),
                ok: false,
                message: "Remote input is OFF on Laptop — enable it in Desktop GUI -> Devices".into(),
            })),
        };
        let _ = link.send_envelope(&env).await;
    }

    async fn dispatch_envelope(self: &Arc<Self>, link: &Arc<IrohLink>, env: Envelope) {
        let peer_id = link.remote_id();
        let peer_str = peer_id.to_string();
        let dev = self.store.get(&peer_str).ok().flatten();
        if dev.as_ref().is_none_or(|d| d.revoked) {
            link.close("revoked").await;
            return;
        }
        let dev = dev.unwrap();
        self.last_seen.write().await.insert(peer_id, now_unix_ms());
        if let Some(rtt) = link.rtt_ms() {
            self.last_rtt_ms.write().await.insert(peer_id, rtt);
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
            Some(Body::BatteryStatus(b)) if dev.capabilities.battery => {
                self.peer_battery.write().await.insert(
                    peer_id,
                    PeerBattery {
                        level: b.level.min(100),
                        charging: b.charging,
                        updated_at_unix_ms: now_unix_ms(),
                    },
                );
            }
            Some(Body::NotificationPost(post)) if dev.capabilities.notifications => {
                if let Some(ref bridge) = self.notifications {
                    if let Err(err) = bridge.post_from_phone(&peer_str, &dev.name, &post).await {
                        warn!("failed to post notification: {err}");
                    } else {
                        let app = if post.app_name.is_empty() {
                            "Phone".to_string()
                        } else {
                            post.app_name.clone()
                        };
                        self.record_activity("notification", format!("Notification from {app}"))
                            .await;
                    }
                }
            }
            Some(Body::NotificationDismiss(d)) if dev.capabilities.notifications => {
                if let Some(ref bridge) = self.notifications {
                    let _ = bridge.close_from_remote(&peer_str, &d.notif_id).await;
                }
            }
            Some(Body::MediaState(m)) if dev.capabilities.media_control => {
                self.phone_media.write().await.insert(
                    peer_id,
                    MediaSummary {
                        source: "phone".into(),
                        player_name: m.player_name,
                        title: m.title,
                        artist: m.artist,
                        album: m.album,
                        playing: m.playing,
                        position_ms: m.position_ms,
                        duration_ms: m.duration_ms,
                    },
                );
            }
            Some(Body::MediaCommand(cmd)) if dev.capabilities.media_control => {
                if let Some(ref dbus) = self.dbus {
                    if let Err(err) = mpris::control_desktop_media(dbus, &cmd.action).await {
                        warn!("MPRIS command failed: {err}");
                    }
                }
            }
            Some(Body::ClipboardUpdate(update)) if dev.capabilities.clipboard => {
                let accepted = {
                    let mut guard = self.clipboard_guard.lock().await;
                    guard
                        .accept_incoming(&update)
                        .map(|(m, d)| (m.to_string(), d.to_vec()))
                };
                if let Some((mime, bytes)) = accepted {
                    if let Some(ref h) = self.clipboard_handle {
                        if let Err(err) = h.set_selection(mime.clone(), bytes) {
                            warn!("failed setting Wayland clipboard: {err}");
                        } else {
                            self.record_activity("clipboard", format!("Clipboard synced ({mime})"))
                                .await;
                        }
                    }
                }
            }
            Some(Body::PointerEvent(ev)) => {
                if !dev.capabilities.remote_input {
                    self.notify_input_disabled(link).await;
                    return;
                }
                if let Some(ref input) = self.virtual_input {
                    let _ = input.send_pointer(ev);
                }
            }
            Some(Body::KeyEvent(ev)) => {
                if !dev.capabilities.remote_input {
                    self.notify_input_disabled(link).await;
                    return;
                }
                if let Some(ref input) = self.virtual_input {
                    let _ = input.send_key(ev);
                }
            }
            Some(Body::RemoteCommandExec(exec)) => {
                let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                if exec.command_id == "__list__" {
                    if dev.capabilities.remote_commands {
                        let list_env = Envelope {
                            version: PROTOCOL_VERSION,
                            id: msg_id,
                            reply_to: env.id,
                            body: Some(Body::RemoteCommandList(RemoteCommandList {
                                commands: self.commands.wire_specs(),
                            })),
                        };
                        let _ = link.send_envelope(&list_env).await;
                    }
                    return;
                }
                let (ok, message) = if !dev.capabilities.remote_commands {
                    (false, "Enable 'Remote commands' in Laptop Desktop GUI -> Devices".into())
                } else {
                    self.commands.execute(&exec.command_id).await
                };
                if ok {
                    self.record_activity("command", format!("Command: {}", exec.command_id))
                        .await;
                }
                let res_env = Envelope {
                    version: PROTOCOL_VERSION,
                    id: msg_id,
                    reply_to: env.id,
                    body: Some(Body::RemoteCommandResult(RemoteCommandResult {
                        command_id: exec.command_id,
                        ok,
                        message,
                    })),
                };
                let _ = link.send_envelope(&res_env).await;
            }
            Some(Body::FileOffer(offer)) => {
                let msg_id = self.next_msg_id.fetch_add(1, Ordering::Relaxed);
                if !dev.capabilities.file_transfer {
                    let reject = build_file_accept(
                        msg_id,
                        env.id,
                        offer.transfer_id,
                        false,
                        0,
                        "file_transfer capability is disabled on laptop".into(),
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
            Some(Body::AndroidAppList(list)) if dev.capabilities.screen_mirror => {
                match self.mirror.apply_app_catalog_batch(&peer_str, list).await {
                    Ok(Some(count)) => {
                        self.record_activity(
                            "apps",
                            format!("Synced {count} Android app(s) from {}", dev.name),
                        )
                        .await;
                    }
                    Ok(None) => {}
                    Err(err) => warn!("failed saving Android app catalog: {err}"),
                }
            }
            _ => {}
        }
    }

    async fn handle_file_chunk(
        &self,
        link: &Arc<IrohLink>,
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
                    match rx.finalize() {
                        Ok((saved_path, hash)) => {
                            let saved_str = saved_path.display().to_string();
                            if let Some(st) = self.transfers.write().await.get_mut(&transfer_id) {
                                st.state = "completed".into();
                                st.saved_path = Some(saved_str.clone());
                            }
                            let name = saved_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file")
                                .to_string();
                            self.record_activity(
                                "file",
                                format!("Received {name} (BLAKE3 verified)"),
                            )
                            .await;
                            if let Some(ref bridge) = self.notifications {
                                let _ = bridge
                                    .notify_local("File Received", &format!("Saved {name}"))
                                    .await;
                            }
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

    async fn get_or_connect_link(
        &self,
        state: &Arc<Self>,
        peer_id: EndpointId,
    ) -> Result<Arc<IrohLink>> {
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

        let mut last_err = None;
        for attempt in 0..2 {
            let link = if attempt == 0 {
                state.get_or_connect_link(state, peer_id).await
            } else {
                match tokio::time::timeout(
                    Duration::from_secs(8),
                    state.node.connect_trusted(peer_id),
                )
                .await
                {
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
                    state.last_rtt_ms.write().await.insert(peer_id, rtt_ms);
                    state.last_seen.write().await.insert(peer_id, now_unix_ms());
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

    async fn start_file_send(
        state: Arc<Self>,
        peer_id: EndpointId,
        path: PathBuf,
    ) -> Result<String> {
        let dev = state
            .store
            .get(&peer_id.to_string())?
            .ok_or_else(|| anyhow::anyhow!("device not paired"))?;
        if dev.revoked {
            anyhow::bail!("device is revoked");
        }
        if !dev.capabilities.file_transfer {
            anyhow::bail!("file_transfer capability is disabled for {}", dev.name);
        }

        let transfer_id = format!("tx-{}", now_unix_ms());
        let msg_id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
        let (offer_env, expected_hash, total_bytes, safe_name) =
            build_file_offer(transfer_id.clone(), &path, msg_id)?;
        let link = state.get_or_connect_link(&state, peer_id).await?;

        state.transfers.write().await.insert(
            transfer_id.clone(),
            TransferStatus {
                transfer_id: transfer_id.clone(),
                direction: "send".into(),
                file_name: safe_name,
                bytes_done: 0,
                total_bytes,
                state: "offering".into(),
                saved_path: Some(path.display().to_string()),
                error: None,
            },
        );

        let (acc_tx, acc_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        state
            .pending_offers
            .lock()
            .await
            .insert(transfer_id.clone(), acc_tx);
        state
            .pending_done
            .lock()
            .await
            .insert(transfer_id.clone(), done_tx);

        if let Err(err) = link.send_envelope(&offer_env).await {
            state.pending_offers.lock().await.remove(&transfer_id);
            state.pending_done.lock().await.remove(&transfer_id);
            return Err(err.into());
        }

        let tid_bg = transfer_id.clone();
        tokio::spawn(async move {
            let acc = match tokio::time::timeout(Duration::from_secs(15), acc_rx).await {
                Ok(Ok(a)) => a,
                _ => {
                    state.pending_offers.lock().await.remove(&tid_bg);
                    state.pending_done.lock().await.remove(&tid_bg);
                    if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                        st.state = "failed".into();
                        st.error = Some("offer timed out".into());
                    }
                    return;
                }
            };
            if !acc.accepted {
                state.pending_done.lock().await.remove(&tid_bg);
                if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                    st.state = "rejected".into();
                    st.error = Some(acc.reason);
                }
                return;
            }
            if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                st.state = "sending".into();
                st.bytes_done = acc.resume_offset;
            }

            let transfers = state.transfers.clone();
            let tid_prog = tid_bg.clone();
            let stream_res = stream_file_chunks(
                &*link,
                &tid_bg,
                &path,
                acc.resume_offset,
                &state.next_msg_id,
                move |done| {
                    if let Ok(mut map) = transfers.try_write() {
                        if let Some(st) = map.get_mut(&tid_prog) {
                            st.bytes_done = done;
                        }
                    }
                },
            )
            .await;

            if let Err(err) = stream_res {
                state.pending_done.lock().await.remove(&tid_bg);
                if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                    st.state = "failed".into();
                    st.error = Some(err.to_string());
                }
                return;
            }

            match tokio::time::timeout(Duration::from_secs(30), done_rx).await {
                Ok(Ok(done)) if done.ok && done.blake3_hash == expected_hash.as_slice() => {
                    let fname = if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                        st.bytes_done = total_bytes;
                        st.state = "completed".into();
                        st.file_name.clone()
                    } else {
                        "file".into()
                    };
                    state
                        .record_activity("file", format!("Sent {fname} (BLAKE3 verified)"))
                        .await;
                }
                Ok(Ok(done)) => {
                    if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                        st.state = "failed".into();
                        st.error = Some(if done.reason.is_empty() {
                            "hash mismatch".into()
                        } else {
                            done.reason
                        });
                    }
                }
                _ => {
                    state.pending_done.lock().await.remove(&tid_bg);
                    if let Some(st) = state.transfers.write().await.get_mut(&tid_bg) {
                        st.state = "failed".into();
                        st.error = Some("completion ack timed out".into());
                    }
                }
            }
        });

        Ok(transfer_id)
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
                let qr_rows = build_qr_rows(&qr_json);
                *state.pairing_session.lock().await = Some(offer.session);
                IpcResponse::PairOffer {
                    qr: offer.qr,
                    qr_json,
                    qr_rows,
                }
            }
            IpcRequest::ListDevices => match state.store.list() {
                Ok(devs) => {
                    let peers = state.peers.read().await;
                    let batts = state.peer_battery.read().await;
                    let rtts = state.last_rtt_ms.read().await;
                    let seens = state.last_seen.read().await;
                    let devices = devs
                        .into_iter()
                        .map(|d| {
                            let parsed = d.parsed_endpoint_id().ok();
                            let live = parsed
                                .and_then(|id| peers.get(&id))
                                .filter(|p| p.link.is_alive());
                            let battery = parsed.and_then(|id| batts.get(&id).cloned());
                            let last_rtt_ms = parsed.and_then(|id| {
                                live.and_then(|p| p.link.rtt_ms())
                                    .or_else(|| rtts.get(&id).copied())
                            });
                            let last_seen_unix_ms = parsed.and_then(|id| seens.get(&id).copied());
                            DeviceStatus {
                                endpoint_id: d.endpoint_id,
                                name: d.name,
                                kind: d.kind,
                                revoked: d.revoked,
                                connected: live.is_some(),
                                link_kind: live.map(|p| format!("{:?}", p.link.kind())),
                                last_rtt_ms,
                                last_seen_unix_ms,
                                battery,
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
                    Ok((pong, rtt_ms, link_kind)) => {
                        state
                            .record_activity(
                                "ping",
                                format!(
                                    "Ping to {} ({rtt_ms} ms via {link_kind:?})",
                                    pong.device_name
                                ),
                            )
                            .await;
                        IpcResponse::Pong {
                            endpoint_id: target_id.to_string(),
                            device_name: pong.device_name,
                            rtt_ms,
                            link_kind: format!("{link_kind:?}"),
                        }
                    }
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
                Ok(()) => {
                    if enabled {
                        if let Ok(parsed) = endpoint_id.parse::<EndpointId>() {
                            if capability == "remote_commands" {
                                state.push_command_list(&parsed).await;
                            } else if capability == "screen_mirror" {
                                state.request_android_apps(&parsed).await;
                            }
                        }
                    }
                    IpcResponse::Ok {
                        message: format!("set {capability}={enabled} on {endpoint_id}"),
                    }
                }
                Err(e) => IpcResponse::Error {
                    message: e.to_string(),
                },
            },
            IpcRequest::FindPhone {
                endpoint_id,
                active,
            } => {
                let target_id = match resolve_target_peer(&state.store, endpoint_id) {
                    Ok(id) => id,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                let dev = state.store.get(&target_id.to_string()).ok().flatten();
                if dev.as_ref().is_none_or(|d| !d.capabilities.find_phone) {
                    return IpcResponse::Error {
                        message: "find_phone capability disabled".into(),
                    };
                }
                let id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let env = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: 0,
                    body: Some(Body::FindPhone(FindPhone { active })),
                };
                match state.get_or_connect_link(state, target_id).await {
                    Ok(link) => match link.send_envelope(&env).await {
                        Ok(()) => {
                            let label = dev.as_ref().map(|d| d.name.as_str()).unwrap_or("phone");
                            state
                                .record_activity(
                                    "find",
                                    if active {
                                        format!("Find my phone ringing on {label}")
                                    } else {
                                        format!("Stopped ring on {label}")
                                    },
                                )
                                .await;
                            IpcResponse::Ok {
                                message: if active {
                                    "ringing phone".into()
                                } else {
                                    "stopped phone ring".into()
                                },
                            }
                        }
                        Err(e) => IpcResponse::Error {
                            message: e.to_string(),
                        },
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::SendFile { endpoint_id, path } => {
                let target_id = match resolve_target_peer(&state.store, endpoint_id) {
                    Ok(id) => id,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                match Self::start_file_send(state.clone(), target_id, PathBuf::from(path)).await {
                    Ok(tid) => IpcResponse::Ok {
                        message: format!("started transfer {tid}"),
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::ListTransfers => {
                let list: Vec<TransferStatus> = state
                    .transfers
                    .read()
                    .await
                    .values()
                    .cloned()
                    .collect();
                IpcResponse::Transfers { transfers: list }
            }
            IpcRequest::ListNotifications => {
                let list = match state.notifications {
                    Some(ref bridge) => bridge.list_recent().await,
                    None => Vec::new(),
                };
                IpcResponse::Notifications {
                    notifications: list,
                }
            }
            IpcRequest::ReplyNotification {
                endpoint_id,
                notif_id,
                reply_text,
            } => {
                let Ok(peer_id) = endpoint_id.parse::<EndpointId>() else {
                    return IpcResponse::Error {
                        message: "invalid endpoint_id".into(),
                    };
                };
                let id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let env = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: 0,
                    body: Some(Body::NotificationReply(NotificationReply {
                        notif_id,
                        reply_text,
                    })),
                };
                match state.send_to_live_peer(&peer_id, &env).await {
                    Ok(()) => IpcResponse::Ok {
                        message: "reply sent".into(),
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::DismissNotification {
                endpoint_id,
                notif_id,
            } => {
                if let Some(ref bridge) = state.notifications {
                    let _ = bridge.close_from_remote(&endpoint_id, &notif_id).await;
                }
                if let Ok(peer_id) = endpoint_id.parse::<EndpointId>() {
                    let id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
                    let env = Envelope {
                        version: PROTOCOL_VERSION,
                        id,
                        reply_to: 0,
                        body: Some(Body::NotificationDismiss(NotificationDismiss { notif_id })),
                    };
                    let _ = state.send_to_live_peer(&peer_id, &env).await;
                }
                IpcResponse::Ok {
                    message: "dismissed".into(),
                }
            }
            IpcRequest::ClearNotifications => {
                if let Some(ref bridge) = state.notifications {
                    let _ = bridge.clear_all().await;
                }
                IpcResponse::Ok {
                    message: "cleared notifications".into(),
                }
            }
            IpcRequest::ListActivity => {
                let items = state.recent_activity.read().await.clone();
                IpcResponse::Activity { items }
            }
            IpcRequest::MediaStatus { endpoint_id } => {
                let target = resolve_target_peer(&state.store, endpoint_id).ok();
                let phone = match target {
                    Some(id) => state.phone_media.read().await.get(&id).cloned(),
                    None => None,
                };
                let desktop = match state.dbus {
                    Some(ref conn) => mpris::get_desktop_media(conn).await,
                    None => None,
                };
                IpcResponse::Media { phone, desktop }
            }
            IpcRequest::MediaCommand {
                endpoint_id,
                action,
            } => {
                let target_id = match resolve_target_peer(&state.store, endpoint_id) {
                    Ok(id) => id,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                let dev = state.store.get(&target_id.to_string()).ok().flatten();
                if dev.as_ref().is_none_or(|d| !d.capabilities.media_control) {
                    return IpcResponse::Error {
                        message: "media_control capability disabled".into(),
                    };
                }
                let id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
                let env = Envelope {
                    version: PROTOCOL_VERSION,
                    id,
                    reply_to: 0,
                    body: Some(Body::MediaCommand(MediaCommand {
                        action: action.clone(),
                    })),
                };
                match state.send_to_live_peer(&target_id, &env).await {
                    Ok(()) => IpcResponse::Ok {
                        message: format!("sent media command '{action}'"),
                    },
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::SendClipboardText { endpoint_id, text } => {
                let update = {
                    let mut guard = state.clipboard_guard.lock().await;
                    guard.prepare_outgoing("text/plain", text.as_bytes(), false)
                };
                let Some(update) = update else {
                    return IpcResponse::Ok {
                        message: "clipboard skipped (empty, oversized, or duplicate)".into(),
                    };
                };
                if let Some(ep) = endpoint_id {
                    let Ok(target_id) = resolve_target_peer(&state.store, Some(ep)) else {
                        return IpcResponse::Error {
                            message: "unknown peer".into(),
                        };
                    };
                    let dev = state.store.get(&target_id.to_string()).ok().flatten();
                    if dev.as_ref().is_none_or(|d| !d.capabilities.clipboard) {
                        return IpcResponse::Error {
                            message: "clipboard capability disabled".into(),
                        };
                    }
                    let id = state.next_msg_id.fetch_add(1, Ordering::Relaxed);
                    let env = Envelope {
                        version: PROTOCOL_VERSION,
                        id,
                        reply_to: 0,
                        body: Some(Body::ClipboardUpdate(update)),
                    };
                    match state.send_to_live_peer(&target_id, &env).await {
                        Ok(()) => IpcResponse::Ok {
                            message: "clipboard sent".into(),
                        },
                        Err(e) => IpcResponse::Error {
                            message: e.to_string(),
                        },
                    }
                } else {
                    state.broadcast_clipboard(update).await;
                    IpcResponse::Ok {
                        message: "clipboard broadcast".into(),
                    }
                }
            }
            IpcRequest::ListCommands => IpcResponse::Commands {
                commands: state.commands.list().to_vec(),
            },
            IpcRequest::RunCommand {
                endpoint_id: _,
                command_id,
            } => {
                let (ok, message) = state.commands.execute(&command_id).await;
                if ok {
                    IpcResponse::Ok { message }
                } else {
                    IpcResponse::Error { message }
                }
            }
            IpcRequest::ListApps { endpoint_id } => IpcResponse::AndroidApps {
                apps: state.mirror.list_apps(endpoint_id.as_deref()).await,
            },
            IpcRequest::SyncApps { endpoint_id } => {
                let target_id = match ensure_screen_mirror_enabled(&state.store, endpoint_id) {
                    Ok(id) => id,
                    Err(e) => return IpcResponse::Error { message: e.to_string() },
                };
                if !state.has_live_link(&target_id).await {
                    return IpcResponse::Error {
                        message: "peer is offline; cannot sync apps".into(),
                    };
                }
                state.request_android_apps(&target_id).await;
                IpcResponse::Ok {
                    message: "requested Android app catalog sync".into(),
                }
            }
            IpcRequest::LaunchApp {
                endpoint_id,
                package_name,
            } => {
                if let Err(e) = ensure_screen_mirror_enabled(&state.store, endpoint_id) {
                    return IpcResponse::Error { message: e.to_string() };
                }
                match state.mirror.launch_app(&package_name).await {
                    Ok(sess) => {
                        state
                            .record_activity("mirror", format!("Launched {} ({})", sess.label, sess.target))
                            .await;
                        IpcResponse::Ok {
                            message: format!(
                                "running {} [class={} pid={}]",
                                sess.label,
                                sess.window_class.as_deref().unwrap_or("-"),
                                sess.pid
                            ),
                        }
                    }
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::StartMirror {
                endpoint_id,
                keep_awake,
            } => {
                if let Err(e) = ensure_screen_mirror_enabled(&state.store, endpoint_id) {
                    return IpcResponse::Error { message: e.to_string() };
                }
                match state.mirror.start_mirror(keep_awake.unwrap_or(true)).await {
                    Ok(sess) => {
                        state
                            .record_activity("mirror", "Started phone screen mirror".into())
                            .await;
                        IpcResponse::Ok {
                            message: format!("mirror started [pid={}]", sess.pid),
                        }
                    }
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::StartWebcam {
                endpoint_id,
                v4l2_sink,
                facing,
                camera_size,
                preview_window,
            } => {
                if let Err(e) = ensure_screen_mirror_enabled(&state.store, endpoint_id) {
                    return IpcResponse::Error { message: e.to_string() };
                }
                match state
                    .mirror
                    .start_webcam(
                        v4l2_sink,
                        facing,
                        camera_size,
                        preview_window.unwrap_or(false),
                    )
                    .await
                {
                    Ok(sess) => {
                        state
                            .record_activity("webcam", format!("Webcam streaming ({})", sess.target))
                            .await;
                        IpcResponse::Ok {
                            message: format!("{} [pid={}]", sess.label, sess.pid),
                        }
                    }
                    Err(e) => IpcResponse::Error {
                        message: e.to_string(),
                    },
                }
            }
            IpcRequest::StopScrcpy { session_id } => {
                let count = state.mirror.stop_session(session_id.as_deref()).await;
                IpcResponse::Ok {
                    message: format!("stopped {count} scrcpy session(s)"),
                }
            }
            IpcRequest::ListScrcpySessions => IpcResponse::ScrcpySessions {
                sessions: state.mirror.list_sessions().await,
            },
            IpcRequest::ListV4l2Sinks => {
                let (sinks, loopback_loaded) = discover_v4l2_sinks();
                let help = v4l2_setup_help_message(loopback_loaded);
                IpcResponse::V4l2Sinks {
                    sinks,
                    loopback_loaded,
                    help,
                }
            }
        }
    }
}

fn ensure_screen_mirror_enabled(store: &DeviceStore, explicit: Option<String>) -> Result<EndpointId> {
    let target_id = resolve_target_peer(store, explicit)?;
    let dev = store.get(&target_id.to_string())?;
    if dev.is_none_or(|d| !d.capabilities.screen_mirror) {
        anyhow::bail!("screen_mirror capability is disabled (enable 'Screen mirror' for this phone in Devices)");
    }
    Ok(target_id)
}

fn build_qr_rows(qr_json: &str) -> Vec<String> {
    let Ok(code) = QrCode::new(qr_json.as_bytes()) else {
        return Vec::new();
    };
    let width = code.width();
    let colors = code.to_colors();
    colors
        .chunks(width)
        .map(|row| {
            row.iter()
                .map(|c| match c {
                    Color::Dark => '1',
                    Color::Light => '0',
                })
                .collect()
        })
        .collect()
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
