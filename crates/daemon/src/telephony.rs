//! `org.pipewire.Telephony` D-Bus manager, call notifications, audio routing, and media auto-pause.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use phonebridge_core::{
    ipc::{ActiveCallInfo, CallAudioTargetChoice, ContactInfo, TelephonySnapshot},
    sanitize::{phone_numbers_match, sanitize_dial_number, sanitize_dtmf_tones},
};
use tokio::sync::{Mutex, RwLock, mpsc};
use tracing::{info, warn};
use zbus::{
    Connection as DbusConnection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Proxy,
    Variant, message::Type as MsgType,
};

use crate::{mpris, notifications::NotificationBridge};

const TELEPHONY_SERVICE: &str = "org.pipewire.Telephony";
const TELEPHONY_ROOT: &str = "/org/pipewire/Telephony";
const AG_IFACE: &str = "org.pipewire.Telephony.AudioGateway1";
const TRANSPORT_IFACE: &str = "org.pipewire.Telephony.AudioGatewayTransport1";
const CALL_IFACE: &str = "org.pipewire.Telephony.Call1";

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

/// Asynchronous side-effects emitted by [`TelephonyManager`] for `DaemonState` to relay to phone.
#[derive(Debug, Clone)]
pub enum TelephonyEvent {
    CallStartedPausePhoneMedia,
    GatewayStateChanged,
}

struct InnerTelephony {
    dbus: DbusConnection,
    notifications: Option<Arc<NotificationBridge>>,
    contacts: RwLock<Vec<ContactInfo>>,
    audio_target: Mutex<CallAudioTargetChoice>,
    snapshot: RwLock<TelephonySnapshot>,
    ringing_notifs: Mutex<HashSet<String>>,
    media_paused_by_call: Mutex<bool>,
    had_any_call: Mutex<bool>,
    ev_tx: mpsc::UnboundedSender<TelephonyEvent>,
}

/// Supervises PipeWire's Bluetooth HFP `org.pipewire.Telephony` D-Bus interfaces cleanly.
pub struct TelephonyManager {
    inner: Arc<InnerTelephony>,
}

impl TelephonyManager {
    /// Connects to the session bus, initializes telemetry with the saved `initial_audio_target`, and spawns signal observation.
    pub async fn connect(
        notifications: Option<Arc<NotificationBridge>>,
        initial_audio_target: CallAudioTargetChoice,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<TelephonyEvent>)> {
        let dbus = DbusConnection::session().await?;
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let inner = Arc::new(InnerTelephony {
            dbus,
            notifications,
            contacts: RwLock::new(Vec::new()),
            audio_target: Mutex::new(initial_audio_target),
            snapshot: RwLock::new(TelephonySnapshot {
                gateway_path: None,
                bluetooth_address: None,
                sco_state: None,
                reject_sco: None,
                audio_target: initial_audio_target,
                media_audio_target: CallAudioTargetChoice::Phone,
                bluetooth_connected: false,
                a2dp_connected: false,
                calls: Vec::new(),
                last_error: None,
            }),
            ringing_notifs: Mutex::new(HashSet::new()),
            media_paused_by_call: Mutex::new(false),
            had_any_call: Mutex::new(false),
            ev_tx,
        });

        let _ = inner.refresh_from_dbus().await;

        let bg = inner.clone();
        tokio::spawn(async move {
            bg.watch_loop().await;
        });

        Ok((Arc::new(Self { inner }), ev_rx))
    }

    /// Replaces cached contacts used for resolving incoming/active caller names (never logged).
    pub async fn set_contacts(&self, contacts: Vec<ContactInfo>) {
        *self.inner.contacts.write().await = contacts;
        let _ = self.inner.refresh_from_dbus().await;
    }

    /// Returns the latest telephony state snapshot.
    pub async fn snapshot(&self) -> TelephonySnapshot {
        let _ = self.inner.refresh_from_dbus().await;
        self.inner.snapshot.read().await.clone()
    }

    /// Dials a validated phone number via `AudioGateway1.Dial`.
    pub async fn dial(&self, raw_number: &str) -> Result<String> {
        let clean = sanitize_dial_number(raw_number).map_err(anyhow::Error::msg)?;
        let gw = self.require_gateway().await?;
        let target = *self.inner.audio_target.lock().await;
        let _ = self
            .inner
            .apply_reject_sco(&gw, target == CallAudioTargetChoice::Phone)
            .await;

        let proxy = Proxy::new(&self.inner.dbus, TELEPHONY_SERVICE, gw.as_str(), AG_IFACE).await?;
        let _: () = proxy
            .call("Dial", &(clean.as_str(),))
            .await
            .context("AudioGateway1.Dial failed")?;
        info!(gateway = %gw, "initiated HFP outgoing call");
        let _ = self.inner.refresh_from_dbus().await;
        Ok(gw)
    }

    /// Answers an incoming/waiting call cleanly (dynamically resolving call object path).
    pub async fn answer(&self, explicit_call_path: Option<&str>) -> Result<String> {
        let _ = self.inner.refresh_from_dbus().await;
        let path = match explicit_call_path {
            Some(p) => p.to_string(),
            None => self.pick_incoming_call_path().await?,
        };
        let gw = self.inner.snapshot.read().await.gateway_path.clone();
        if let Some(ref g) = gw {
            let target = *self.inner.audio_target.lock().await;
            let _ = self
                .inner
                .apply_reject_sco(g, target == CallAudioTargetChoice::Phone)
                .await;
        }
        let proxy = Proxy::new(
            &self.inner.dbus,
            TELEPHONY_SERVICE,
            path.as_str(),
            CALL_IFACE,
        )
        .await?;
        let _: () = proxy
            .call("Answer", &())
            .await
            .context("Call1.Answer failed")?;
        info!(call_path = %path, "answered HFP call");
        if let Some(ref nb) = self.inner.notifications {
            let _ = nb.close_incoming_call(&path).await;
        }
        let _ = self.inner.refresh_from_dbus().await;
        Ok(path)
    }

    /// Hangs up an active/incoming call or falls back to `AudioGateway1.HangupAll`.
    pub async fn hangup(&self, explicit_call_path: Option<&str>) -> Result<String> {
        let _ = self.inner.refresh_from_dbus().await;
        let snap = self.inner.snapshot.read().await.clone();
        let target_call = explicit_call_path
            .map(str::to_string)
            .or_else(|| snap.calls.first().map(|c| c.call_path.clone()));

        if let Some(path) = target_call {
            let proxy = Proxy::new(
                &self.inner.dbus,
                TELEPHONY_SERVICE,
                path.as_str(),
                CALL_IFACE,
            )
            .await?;
            let _: () = proxy
                .call("Hangup", &())
                .await
                .context("Call1.Hangup failed")?;
            info!(call_path = %path, "hung up HFP call");
            if let Some(ref nb) = self.inner.notifications {
                let _ = nb.close_incoming_call(&path).await;
            }
            let _ = self.inner.refresh_from_dbus().await;
            return Ok(path);
        }

        let gw = self.require_gateway().await?;
        let proxy = Proxy::new(&self.inner.dbus, TELEPHONY_SERVICE, gw.as_str(), AG_IFACE).await?;
        let _: () = proxy
            .call("HangupAll", &())
            .await
            .context("AudioGateway1.HangupAll failed")?;
        info!(gateway = %gw, "hung up all HFP calls");
        let _ = self.inner.refresh_from_dbus().await;
        Ok(gw)
    }

    /// Sends validated DTMF tones (`0-9`, `*`, `#`, `A-D`) during an active call.
    pub async fn send_dtmf(&self, raw_tones: &str) -> Result<()> {
        let tones = sanitize_dtmf_tones(raw_tones).map_err(anyhow::Error::msg)?;
        let gw = self.require_gateway().await?;
        let proxy = Proxy::new(&self.inner.dbus, TELEPHONY_SERVICE, gw.as_str(), AG_IFACE).await?;
        let _: () = proxy
            .call("SendTones", &(tones.as_str(),))
            .await
            .context("AudioGateway1.SendTones failed")?;
        info!(gateway = %gw, "sent DTMF tones");
        Ok(())
    }

    /// Switches call audio routing between Laptop (PipeWire HFP SCO) and Phone (`RejectSCO=true`).
    pub async fn set_audio_target(&self, target: CallAudioTargetChoice) -> Result<()> {
        *self.inner.audio_target.lock().await = target;
        let _ = self.inner.refresh_from_dbus().await;
        let (gw, has_active_call) = {
            let snap = self.inner.snapshot.read().await;
            (snap.gateway_path.clone(), !snap.calls.is_empty())
        };
        if let Some(gw_path) = gw {
            let reject = target == CallAudioTargetChoice::Phone;
            self.inner.apply_reject_sco(&gw_path, reject).await?;
            if !reject
                && has_active_call
                && let Ok(tproxy) = Proxy::new(
                    &self.inner.dbus,
                    TELEPHONY_SERVICE,
                    gw_path.as_str(),
                    TRANSPORT_IFACE,
                )
                .await
            {
                let _ = tproxy.call::<_, _, ()>("Activate", &()).await;
            }
            info!(gateway = %gw_path, ?target, "updated HFP RejectSCO routing");
        }
        let _ = self.inner.refresh_from_dbus().await;
        Ok(())
    }

    async fn require_gateway(&self) -> Result<String> {
        let _ = self.inner.refresh_from_dbus().await;
        let snap = self.inner.snapshot.read().await;
        snap.gateway_path
            .clone()
            .context("No Bluetooth HFP phone gateway found on org.pipewire.Telephony (pair and connect phone Bluetooth first)")
    }

    async fn pick_incoming_call_path(&self) -> Result<String> {
        let snap = self.inner.snapshot.read().await;
        snap.calls
            .iter()
            .find(|c| matches!(c.state.as_str(), "incoming" | "waiting"))
            .map(|c| c.call_path.clone())
            .context("no incoming or waiting call to answer")
    }
}

impl InnerTelephony {
    async fn watch_loop(self: Arc<Self>) {
        loop {
            let stream_res = MatchRule::builder()
                .sender(TELEPHONY_SERVICE)
                .msg_type(MsgType::Signal)
                .build();
            let Ok(rule) = stream_res else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Ok(mut stream) = MessageStream::for_match_rule(rule, &self.dbus, None).await else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };

            let mut safety_tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tokio::select! {
                    msg = stream.next() => {
                        match msg {
                            Some(Ok(_)) => {
                                let _ = self.refresh_from_dbus().await;
                            }
                            Some(Err(err)) => {
                                warn!("telephony D-Bus signal stream error: {err}");
                                break;
                            }
                            None => break,
                        }
                    }
                    _ = safety_tick.tick() => {
                        let _ = self.refresh_from_dbus().await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    async fn apply_reject_sco(&self, gw_path: &str, reject: bool) -> Result<()> {
        let props_proxy = Proxy::new(
            &self.dbus,
            TELEPHONY_SERVICE,
            gw_path,
            "org.freedesktop.DBus.Properties",
        )
        .await?;
        let val = Variant::from(reject);
        let _: () = props_proxy
            .call("Set", &(TRANSPORT_IFACE, "RejectSCO", &val))
            .await
            .context("failed setting AudioGatewayTransport1.RejectSCO")?;
        Ok(())
    }

    async fn refresh_from_dbus(&self) -> Result<()> {
        let call_fut = async {
            let om = Proxy::new(
                &self.dbus,
                TELEPHONY_SERVICE,
                TELEPHONY_ROOT,
                "org.freedesktop.DBus.ObjectManager",
            )
            .await?;
            om.call::<_, _, ManagedObjects>("GetManagedObjects", &())
                .await
                .map_err(anyhow::Error::from)
        };

        let objs: ManagedObjects =
            match tokio::time::timeout(Duration::from_secs(3), call_fut).await {
                Ok(Ok(v)) => v,
                Ok(Err(err)) => {
                    let mut snap = self.snapshot.write().await;
                    snap.gateway_path = None;
                    snap.calls.clear();
                    snap.last_error = Some(err.to_string());
                    self.reconcile_calls(&[]).await;
                    return Ok(());
                }
                Err(_) => {
                    let mut snap = self.snapshot.write().await;
                    snap.gateway_path = None;
                    snap.calls.clear();
                    snap.last_error = Some("org.pipewire.Telephony D-Bus call timed out".into());
                    self.reconcile_calls(&[]).await;
                    return Ok(());
                }
            };

        let mut gateway_path: Option<String> = None;
        let mut bluetooth_address: Option<String> = None;
        let mut sco_state: Option<String> = None;
        let mut reject_sco: Option<bool> = None;
        let mut raw_calls: Vec<ActiveCallInfo> = Vec::new();
        let contacts = self.contacts.read().await;

        let mut sorted_paths: Vec<(&OwnedObjectPath, _)> = objs.iter().collect();
        sorted_paths.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));

        for (obj_path, ifaces) in sorted_paths {
            let p_str = obj_path.as_str().to_string();
            if let Some(ag_props) = ifaces.get(AG_IFACE)
                && gateway_path.is_none()
            {
                gateway_path = Some(p_str.clone());
                bluetooth_address = owned_str(ag_props.get("Address"));
                if let Some(t_props) = ifaces.get(TRANSPORT_IFACE) {
                    sco_state = owned_str(t_props.get("State"));
                    reject_sco = owned_bool(t_props.get("RejectSCO"));
                }
            }
            if let Some(call_props) = ifaces.get(CALL_IFACE) {
                let line = owned_str(call_props.get("LineIdentification")).unwrap_or_default();
                let incoming_line = owned_str(call_props.get("IncomingLine")).unwrap_or_default();
                let ag_name = owned_str(call_props.get("Name")).unwrap_or_default();
                let state = owned_str(call_props.get("State")).unwrap_or_else(|| "unknown".into());
                let phone_number = if !line.is_empty() {
                    line
                } else {
                    incoming_line
                };
                let contact_name = resolve_contact_name(&contacts, &phone_number).or({
                    if !ag_name.is_empty() {
                        Some(ag_name)
                    } else {
                        None
                    }
                });
                let gw_parent = p_str
                    .rsplit_once("/call")
                    .map(|(prefix, _)| prefix.to_string())
                    .unwrap_or_else(|| "/org/pipewire/Telephony/ag1".into());
                raw_calls.push(ActiveCallInfo {
                    call_path: p_str,
                    gateway_path: gw_parent,
                    phone_number,
                    contact_name,
                    state,
                });
            }
        }
        drop(contacts);

        let audio_target = *self.audio_target.lock().await;
        let want_reject = audio_target == CallAudioTargetChoice::Phone;
        if let Some(ref gw_path) = gateway_path
            && reject_sco != Some(want_reject)
        {
            if let Err(err) = self.apply_reject_sco(gw_path, want_reject).await {
                warn!(gateway = %gw_path, ?audio_target, "failed syncing HFP RejectSCO: {err}");
            } else {
                reject_sco = Some(want_reject);
                info!(gateway = %gw_path, ?audio_target, "synced HFP RejectSCO routing on gateway");
            }
        }

        let gw_changed = {
            let mut snap = self.snapshot.write().await;
            let changed = snap.gateway_path != gateway_path || snap.reject_sco != reject_sco;
            snap.gateway_path = gateway_path;
            snap.bluetooth_address = bluetooth_address;
            snap.sco_state = sco_state;
            snap.reject_sco = reject_sco;
            snap.audio_target = audio_target;
            snap.calls = raw_calls.clone();
            snap.last_error = None;
            changed
        };
        if gw_changed {
            let _ = self.ev_tx.send(TelephonyEvent::GatewayStateChanged);
        }

        self.reconcile_calls(&raw_calls).await;
        Ok(())
    }

    async fn reconcile_calls(&self, calls: &[ActiveCallInfo]) {
        // 1. Sync incoming call notification cards (actions: Answer / Reject).
        let current_ringing: HashSet<String> = calls
            .iter()
            .filter(|c| matches!(c.state.as_str(), "incoming" | "waiting"))
            .map(|c| c.call_path.clone())
            .collect();

        if let Some(ref nb) = self.notifications {
            let to_close: Vec<String> = {
                let mut set = self.ringing_notifs.lock().await;
                let closed: Vec<String> = set.difference(&current_ringing).cloned().collect();
                for cp in &closed {
                    set.remove(cp);
                }
                closed
            };
            for cp in to_close {
                let _ = nb.close_incoming_call(&cp).await;
            }
            for call in calls {
                if current_ringing.contains(&call.call_path) {
                    let newly_added = self
                        .ringing_notifs
                        .lock()
                        .await
                        .insert(call.call_path.clone());
                    if newly_added {
                        info!(call_path = %call.call_path, "incoming HFP call");
                    }
                    let caller = call
                        .contact_name
                        .clone()
                        .unwrap_or_else(|| call.phone_number.clone());
                    let _ = nb
                        .show_incoming_call(&call.call_path, &caller, &call.phone_number)
                        .await;
                }
            }
        }

        // 2. Auto-pause desktop MPRIS + notify phone to pause media while any call is active.
        let any_call_now = !calls.is_empty();
        let mut had_call = self.had_any_call.lock().await;
        if any_call_now && !*had_call {
            *had_call = true;
            if let Some(media) = mpris::get_desktop_media(&self.dbus).await
                && media.playing
                && mpris::control_desktop_media(&self.dbus, "pause")
                    .await
                    .unwrap_or(false)
            {
                *self.media_paused_by_call.lock().await = true;
                info!("paused desktop media playback for active call");
            }
            let _ = self.ev_tx.send(TelephonyEvent::CallStartedPausePhoneMedia);
        } else if !any_call_now && *had_call {
            *had_call = false;
            let mut paused = self.media_paused_by_call.lock().await;
            if *paused {
                let _ = mpris::control_desktop_media(&self.dbus, "play").await;
                *paused = false;
                info!("resumed desktop media playback after call ended");
            }
        }
    }
}

/// Resolves a caller/recipient display name using strict subscriber-suffix matching.
pub fn resolve_contact_name(contacts: &[ContactInfo], number: &str) -> Option<String> {
    if number.trim().is_empty() {
        return None;
    }
    contacts
        .iter()
        .find(|c| phone_numbers_match(&c.phone_number, number))
        .map(|c| c.display_name.clone())
        .filter(|s| !s.is_empty())
}

fn owned_str(v: Option<&OwnedVariant>) -> Option<String> {
    v.and_then(|val| String::try_from(val.clone()).ok())
}

fn owned_bool(v: Option<&OwnedVariant>) -> Option<bool> {
    v.and_then(|val| bool::try_from(val.clone()).ok())
}
