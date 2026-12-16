//! BlueZ A2DP media audio router (`org.bluez`) so phone media audio is toggleable
//! between Phone speakers (`DisconnectProfile` A2DP Source) and Laptop speakers (`ConnectProfile`),
//! independent of Bluetooth HFP call routing (`org.pipewire.Telephony`).

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use phonebridge_core::ipc::CallAudioTargetChoice;
use tokio::sync::{Mutex, RwLock, mpsc};
use tracing::{debug, info, warn};
use zbus::{
    Connection as DbusConnection, MatchRule, OwnedObjectPath, OwnedVariant, Proxy,
    message::Type as MsgType,
};

const BLUEZ_SERVICE: &str = "org.bluez";
const BLUEZ_ROOT: &str = "/";
const DEVICE1_IFACE: &str = "org.bluez.Device1";
const MEDIA_TRANSPORT_IFACE: &str = "org.bluez.MediaTransport1";

/// Bluetooth A2DP Audio Source UUID (on Android phones streaming media to Linux).
pub const UUID_A2DP_SOURCE: &str = "0000110a-0000-1000-8000-00805f9b34fb";
/// Bluetooth A2DP Audio Sink UUID (reported by Linux `MediaTransport1`).
pub const UUID_A2DP_SINK: &str = "0000110b-0000-1000-8000-00805f9b34fb";

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

/// Snapshot of phone Bluetooth A2DP media audio routing state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaAudioSnapshot {
    pub target: CallAudioTargetChoice,
    pub bluetooth_connected: bool,
    pub a2dp_connected: bool,
}

#[derive(Debug, Clone)]
struct PhoneBluezDevice {
    object_path: String,
    connected: bool,
    a2dp_connected: bool,
}

struct InnerMediaRouter {
    dbus: DbusConnection,
    target: Mutex<CallAudioTargetChoice>,
    snapshot: RwLock<MediaAudioSnapshot>,
    last_disconnect_attempt: Mutex<HashMap<String, Instant>>,
    ev_tx: mpsc::UnboundedSender<MediaAudioSnapshot>,
}

/// Manages Bluetooth A2DP media audio routing for connected phone devices via BlueZ D-Bus.
pub struct MediaAudioManager {
    inner: Arc<InnerMediaRouter>,
}

impl MediaAudioManager {
    /// Connects to the system bus (`org.bluez`), enforces `initial_target`, and watches BT state changes.
    pub async fn connect(
        initial_target: CallAudioTargetChoice,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<MediaAudioSnapshot>)> {
        let dbus = DbusConnection::system()
            .await
            .context("failed connecting to system D-Bus for org.bluez")?;
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let init_snap = MediaAudioSnapshot {
            target: initial_target,
            bluetooth_connected: false,
            a2dp_connected: false,
        };
        let inner = Arc::new(InnerMediaRouter {
            dbus,
            target: Mutex::new(initial_target),
            snapshot: RwLock::new(init_snap),
            last_disconnect_attempt: Mutex::new(HashMap::new()),
            ev_tx,
        });

        let _ = inner.reconcile(false).await;

        let bg = inner.clone();
        tokio::spawn(async move {
            bg.watch_loop().await;
        });

        Ok((Arc::new(Self { inner }), ev_rx))
    }

    /// Returns the latest BlueZ phone A2DP routing snapshot.
    pub async fn snapshot(&self) -> MediaAudioSnapshot {
        let _ = self.inner.reconcile(false).await;
        self.inner.snapshot.read().await.clone()
    }

    /// Switches phone A2DP media audio routing between Phone (`DisconnectProfile`) and Laptop (`ConnectProfile`).
    pub async fn set_target(&self, target: CallAudioTargetChoice) -> Result<MediaAudioSnapshot> {
        *self.inner.target.lock().await = target;
        if target == CallAudioTargetChoice::Phone {
            self.inner.last_disconnect_attempt.lock().await.clear();
        }
        self.inner.apply_target_now(target).await?;
        self.inner
            .reconcile(target == CallAudioTargetChoice::Phone)
            .await?;
        Ok(self.inner.snapshot.read().await.clone())
    }
}

impl InnerMediaRouter {
    async fn watch_loop(self: Arc<Self>) {
        loop {
            let rule = match MatchRule::builder()
                .sender(BLUEZ_SERVICE)
                .msg_type(MsgType::Signal)
                .build()
            {
                Ok(r) => r,
                Err(_) => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };
            let Ok(mut stream) = zbus::MessageStream::for_match_rule(rule, &self.dbus, None).await
            else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };

            let mut safety_tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tokio::select! {
                    msg = stream.next() => {
                        match msg {
                            Some(Ok(_)) => {
                                let _ = self.reconcile(false).await;
                            }
                            Some(Err(err)) => {
                                warn!("BlueZ D-Bus signal stream error: {err}");
                                break;
                            }
                            None => break,
                        }
                    }
                    _ = safety_tick.tick() => {
                        let _ = self.reconcile(false).await;
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    async fn fetch_phone_devices(&self) -> Result<Vec<PhoneBluezDevice>> {
        let call_fut = async {
            let om = Proxy::new(
                &self.dbus,
                BLUEZ_SERVICE,
                BLUEZ_ROOT,
                "org.freedesktop.DBus.ObjectManager",
            )
            .await?;
            om.call::<_, _, ManagedObjects>("GetManagedObjects", &())
                .await
                .context("org.bluez ObjectManager.GetManagedObjects failed")
        };
        let objs: ManagedObjects = tokio::time::timeout(Duration::from_secs(3), call_fut)
            .await
            .context("org.bluez ObjectManager.GetManagedObjects timed out")??;

        let mut active_a2dp_devices: Vec<String> = Vec::new();
        for ifaces in objs.values() {
            if let Some(mt_props) = ifaces.get(MEDIA_TRANSPORT_IFACE) {
                let uuid = owned_str(mt_props.get("UUID")).unwrap_or_default();
                if uuid.eq_ignore_ascii_case(UUID_A2DP_SINK)
                    && let Some(dev_path) = owned_obj_path(mt_props.get("Device"))
                {
                    active_a2dp_devices.push(dev_path);
                }
            }
        }

        let mut out = Vec::new();
        for (obj_path, ifaces) in &objs {
            let Some(dev_props) = ifaces.get(DEVICE1_IFACE) else {
                continue;
            };
            let paired = owned_bool(dev_props.get("Paired")).unwrap_or(false);
            if !paired {
                continue;
            }
            let icon = owned_str(dev_props.get("Icon")).unwrap_or_default();
            let class = owned_u32(dev_props.get("Class")).unwrap_or(0);
            let uuids = owned_str_vec(dev_props.get("UUIDs")).unwrap_or_default();
            if !is_phone_bluez_device(&icon, class, &uuids) {
                continue;
            }
            let path_str = obj_path.as_str().to_string();
            let connected = owned_bool(dev_props.get("Connected")).unwrap_or(false);
            let a2dp_connected = connected && active_a2dp_devices.iter().any(|p| p == &path_str);
            out.push(PhoneBluezDevice {
                object_path: path_str,
                connected,
                a2dp_connected,
            });
        }
        out.sort_by(|a, b| a.object_path.cmp(&b.object_path));
        Ok(out)
    }

    async fn apply_target_now(&self, target: CallAudioTargetChoice) -> Result<()> {
        let devices = self.fetch_phone_devices().await?;
        let connected: Vec<_> = devices.into_iter().filter(|d| d.connected).collect();
        if connected.is_empty() {
            return Ok(());
        }
        match target {
            CallAudioTargetChoice::Phone => {
                for dev in connected {
                    if dev.a2dp_connected {
                        self.disconnect_a2dp(&dev.object_path).await?;
                    }
                }
            }
            CallAudioTargetChoice::Laptop => {
                for dev in connected {
                    if !dev.a2dp_connected {
                        self.connect_a2dp(&dev.object_path).await?;
                    }
                }
            }
        }
        Ok(())
    }

    async fn reconcile(&self, force_disconnect: bool) -> Result<()> {
        let target = *self.target.lock().await;
        let devices = match self.fetch_phone_devices().await {
            Ok(d) => d,
            Err(err) => {
                debug!("BlueZ phone enumeration unavailable: {err}");
                return Ok(());
            }
        };

        let mut bluetooth_connected = false;
        let mut a2dp_connected = false;
        for dev in &devices {
            if dev.connected {
                bluetooth_connected = true;
                if dev.a2dp_connected {
                    a2dp_connected = true;
                }
            }
        }

        if target == CallAudioTargetChoice::Phone && a2dp_connected {
            for dev in &devices {
                if !dev.connected || !dev.a2dp_connected {
                    continue;
                }
                let should_attempt = {
                    let mut guard = self.last_disconnect_attempt.lock().await;
                    let now = Instant::now();
                    let ok = force_disconnect
                        || guard
                            .get(&dev.object_path)
                            .is_none_or(|t| now.duration_since(*t) >= Duration::from_millis(1500));
                    if ok {
                        guard.insert(dev.object_path.clone(), now);
                    }
                    ok
                };
                if should_attempt && let Err(err) = self.disconnect_a2dp(&dev.object_path).await {
                    warn!("failed disconnecting phone Bluetooth A2DP profile: {err}");
                }
            }
            // Refresh state after disconnect attempt so snapshot is accurate right away.
            if let Ok(refreshed) = self.fetch_phone_devices().await {
                bluetooth_connected = refreshed.iter().any(|d| d.connected);
                a2dp_connected = refreshed.iter().any(|d| d.connected && d.a2dp_connected);
            }
        }

        let new_snap = MediaAudioSnapshot {
            target,
            bluetooth_connected,
            a2dp_connected,
        };
        let changed = {
            let mut snap = self.snapshot.write().await;
            let diff = *snap != new_snap;
            *snap = new_snap.clone();
            diff
        };
        if changed {
            let _ = self.ev_tx.send(new_snap);
        }
        Ok(())
    }

    async fn disconnect_a2dp(&self, device_path: &str) -> Result<()> {
        let proxy = Proxy::new(&self.dbus, BLUEZ_SERVICE, device_path, DEVICE1_IFACE).await?;
        match proxy
            .call::<_, _, ()>("DisconnectProfile", &(UUID_A2DP_SOURCE,))
            .await
        {
            Ok(()) => {
                info!("disconnected phone Bluetooth A2DP media audio (plays on phone)");
                Ok(())
            }
            Err(err) if is_benign_bluez_error(&err, "org.bluez.Error.NotConnected") => Ok(()),
            Err(err) => Err(anyhow::anyhow!("Device1.DisconnectProfile failed: {err}")),
        }
    }

    async fn connect_a2dp(&self, device_path: &str) -> Result<()> {
        let proxy = Proxy::new(&self.dbus, BLUEZ_SERVICE, device_path, DEVICE1_IFACE).await?;
        match proxy
            .call::<_, _, ()>("ConnectProfile", &(UUID_A2DP_SOURCE,))
            .await
        {
            Ok(()) => {
                info!("connected phone Bluetooth A2DP media audio (plays on laptop)");
                Ok(())
            }
            Err(err) if is_benign_bluez_error(&err, "org.bluez.Error.AlreadyConnected") => Ok(()),
            Err(err) => Err(anyhow::anyhow!("Device1.ConnectProfile failed: {err}")),
        }
    }
}

/// Identifies Bluetooth phone devices (A2DP Source) while excluding headsets/headphones/speakers.
pub fn is_phone_bluez_device(icon: &str, class: u32, uuids: &[String]) -> bool {
    let icon_lower = icon.to_ascii_lowercase();
    if matches!(
        icon_lower.as_str(),
        "audio-headset" | "audio-headphones" | "audio-card" | "audio-speakers"
    ) {
        return false;
    }
    let has_a2dp_source = uuids
        .iter()
        .any(|u| u.eq_ignore_ascii_case(UUID_A2DP_SOURCE));
    if !has_a2dp_source {
        return false;
    }
    let major_device_class = class & 0x1f00;
    icon_lower == "phone" || major_device_class == 0x0200
}

fn is_benign_bluez_error(err: &zbus::Error, name_substr: &str) -> bool {
    err.to_string().contains(name_substr)
}

fn owned_str(v: Option<&OwnedVariant>) -> Option<String> {
    v.and_then(|val| String::try_from(val.clone()).ok())
}

fn owned_bool(v: Option<&OwnedVariant>) -> Option<bool> {
    v.and_then(|val| bool::try_from(val.clone()).ok())
}

fn owned_u32(v: Option<&OwnedVariant>) -> Option<u32> {
    v.and_then(|val| u32::try_from(val.clone()).ok())
}

fn owned_obj_path(v: Option<&OwnedVariant>) -> Option<String> {
    v.and_then(|val| OwnedObjectPath::try_from(val.clone()).ok())
        .map(|p| p.as_str().to_string())
}

fn owned_str_vec(v: Option<&OwnedVariant>) -> Option<Vec<String>> {
    v.and_then(|val| Vec::<String>::try_from(val.clone()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_phone_from_bluetooth_headset() {
        let phone_uuids = vec![
            UUID_A2DP_SOURCE.to_string(),
            "0000111f-0000-1000-8000-00805f9b34fb".to_string(),
        ];
        assert!(is_phone_bluez_device("phone", 0x5A020C, &phone_uuids));
        assert!(is_phone_bluez_device("", 0x0200, &phone_uuids));

        let headset_uuids = vec![
            UUID_A2DP_SINK.to_string(),
            "0000111e-0000-1000-8000-00805f9b34fb".to_string(),
        ];
        assert!(!is_phone_bluez_device(
            "audio-headset",
            0x240404,
            &headset_uuids
        ));
        // Even if a wearable lists extra UUIDs, headset icons are never treated as phones.
        assert!(!is_phone_bluez_device(
            "audio-headset",
            0x240404,
            &phone_uuids
        ));
    }
}
