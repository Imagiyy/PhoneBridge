//! Desktop `org.freedesktop.Notifications` bridge (with `inline-reply` & dismiss support).

use std::{collections::HashMap, sync::Arc};

use anyhow::Result;
use futures_util::StreamExt;
use phonebridge_core::{ipc::NotificationSummary, proto::NotificationPost};
use tokio::sync::{Mutex, RwLock, mpsc};
use tracing::warn;
use zbus::{Connection, Proxy, Variant};

/// Events produced when the user interacts with a mirrored notification on Linux.
#[derive(Debug, Clone)]
pub enum DesktopNotifEvent {
    Replied {
        endpoint_id: String,
        notif_id: String,
        reply_text: String,
    },
    Dismissed {
        endpoint_id: String,
        notif_id: String,
    },
    CallAction {
        call_path: String,
        action: String,
    },
}

#[derive(Clone)]
struct NotifMaps {
    by_remote: HashMap<(String, String), u32>,
    by_desktop: HashMap<u32, (String, String)>,
    call_by_path: HashMap<String, u32>,
    call_by_desktop: HashMap<u32, String>,
}

/// Manages mirrored phone notifications on the desktop notification daemon.
pub struct NotificationBridge {
    conn: Connection,
    maps: Arc<Mutex<NotifMaps>>,
    recent: Arc<RwLock<Vec<NotificationSummary>>>,
}

impl NotificationBridge {
    /// Connects to the session D-Bus and starts listening for notification actions/replies.
    pub async fn connect() -> Result<(Arc<Self>, mpsc::UnboundedReceiver<DesktopNotifEvent>)> {
        let conn = Connection::session().await?;
        let maps = Arc::new(Mutex::new(NotifMaps {
            by_remote: HashMap::new(),
            by_desktop: HashMap::new(),
            call_by_path: HashMap::new(),
            call_by_desktop: HashMap::new(),
        }));
        let recent = Arc::new(RwLock::new(Vec::new()));

        let (tx, rx) = mpsc::unbounded_channel();
        let bridge = Arc::new(Self { conn, maps, recent });

        let bg = bridge.clone();
        tokio::spawn(async move {
            if let Err(err) = bg.listen_signals(tx).await {
                warn!("notification signal listener stopped: {err}");
            }
        });

        Ok((bridge, rx))
    }

    async fn proxy(&self) -> Result<Proxy<'_>> {
        Ok(Proxy::new(
            &self.conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .await?)
    }

    /// Posts or updates a phone notification on the desktop and records it for the GUI.
    pub async fn post_from_phone(
        &self,
        endpoint_id: &str,
        device_name: &str,
        post: &NotificationPost,
    ) -> Result<bool> {
        let key = (endpoint_id.to_string(), post.notif_id.clone());
        let replace_id = self
            .maps
            .lock()
            .await
            .by_remote
            .get(&key)
            .copied()
            .unwrap_or(0);

        // Safety net against re-syncs from the phone: an exact duplicate of a
        // notification already recorded must not popup again.
        {
            let recent = self.recent.read().await;
            if recent.iter().any(|n| {
                n.endpoint_id == endpoint_id
                    && n.notif_id == post.notif_id
                    && n.posted_at_ms == post.posted_at_ms
                    && n.title == post.title
                    && n.text == post.text
            }) {
                return Ok(false);
            }
        }

        let summary = if post.app_name.is_empty() {
            format!("{device_name}: {}", post.title)
        } else if post.title.is_empty() {
            format!("{} ({device_name})", post.app_name)
        } else {
            format!("[{}] {}", post.app_name, post.title)
        };

        let mut actions: Vec<&str> = Vec::new();
        if post.can_reply {
            actions.push("inline-reply");
            actions.push("Reply");
        }
        actions.push("dismiss");
        actions.push("Dismiss");

        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert("desktop-entry", Variant::from("phonebridge"));
        hints.insert("category", Variant::from("im.received"));

        // Record for the GUI first: a failed desktop popup (e.g. notification
        // daemon unavailable) must not silently drop the notification.
        let item = NotificationSummary {
            endpoint_id: endpoint_id.to_string(),
            notif_id: post.notif_id.clone(),
            app_name: post.app_name.clone(),
            title: post.title.clone(),
            text: post.text.clone(),
            posted_at_ms: post.posted_at_ms,
            can_reply: post.can_reply,
            is_ongoing: post.is_ongoing,
        };
        {
            let mut recent = self.recent.write().await;
            recent.retain(|n| !(n.endpoint_id == endpoint_id && n.notif_id == post.notif_id));
            recent.insert(0, item);
            if recent.len() > 50 {
                recent.truncate(50);
            }
        }

        match self.proxy().await {
            Ok(proxy) => match proxy
                .call(
                    "Notify",
                    &(
                        "PhoneBridge",
                        replace_id,
                        "phone",
                        summary.as_str(),
                        post.text.as_str(),
                        actions,
                        hints,
                        -1i32,
                    ),
                )
                .await
            {
                Ok(desktop_id) => {
                    let mut maps = self.maps.lock().await;
                    maps.by_remote.insert(key, desktop_id);
                    maps.by_desktop
                        .insert(desktop_id, (endpoint_id.to_string(), post.notif_id.clone()));
                }
                Err(err) => {
                    warn!("desktop notification popup failed (stored for GUI): {err}");
                }
            },
            Err(err) => {
                warn!("desktop notification proxy unavailable (stored for GUI): {err}");
            }
        }
        Ok(true)
    }

    /// Shows an informational local desktop notification (e.g. completed file transfer).
    pub async fn notify_local(&self, title: &str, body: &str) -> Result<()> {
        let proxy = self.proxy().await?;
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert("desktop-entry", Variant::from("phonebridge"));
        let empty_actions: Vec<&str> = Vec::new();
        let _: u32 = proxy
            .call(
                "Notify",
                &(
                    "PhoneBridge",
                    0u32,
                    "phone",
                    title,
                    body,
                    empty_actions,
                    hints,
                    5000i32,
                ),
            )
            .await?;
        Ok(())
    }

    /// Shows or updates a high-urgency incoming call notification with Answer/Reject action buttons.
    pub async fn show_incoming_call(
        &self,
        call_path: &str,
        caller_display: &str,
        phone_number: &str,
    ) -> Result<()> {
        let replace_id = self
            .maps
            .lock()
            .await
            .call_by_path
            .get(call_path)
            .copied()
            .unwrap_or(0);

        let title = if caller_display.is_empty() {
            "Incoming call".to_string()
        } else {
            format!("Incoming call: {caller_display}")
        };
        let body = if phone_number.is_empty() || phone_number == caller_display {
            "Answer on laptop or reject".to_string()
        } else {
            phone_number.to_string()
        };

        let actions = vec!["answer", "Answer", "reject", "Reject"];
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert("desktop-entry", Variant::from("phonebridge"));
        hints.insert("category", Variant::from("call.incoming"));
        hints.insert("urgency", Variant::from(2u8));
        hints.insert("resident", Variant::from(true));

        let proxy = self.proxy().await?;
        let desktop_id: u32 = proxy
            .call(
                "Notify",
                &(
                    "PhoneBridge",
                    replace_id,
                    "call-start",
                    title.as_str(),
                    body.as_str(),
                    actions,
                    hints,
                    0i32,
                ),
            )
            .await?;

        let mut maps = self.maps.lock().await;
        maps.call_by_path.insert(call_path.to_string(), desktop_id);
        maps.call_by_desktop
            .insert(desktop_id, call_path.to_string());
        Ok(())
    }

    /// Closes an incoming call notification once the call is answered, rejected, or ends.
    pub async fn close_incoming_call(&self, call_path: &str) -> Result<()> {
        let desktop_id = {
            let mut maps = self.maps.lock().await;
            if let Some(id) = maps.call_by_path.remove(call_path) {
                maps.call_by_desktop.remove(&id);
                Some(id)
            } else {
                None
            }
        };
        if let Some(id) = desktop_id {
            let proxy = self.proxy().await?;
            let _: () = proxy.call("CloseNotification", &(id,)).await?;
        }
        Ok(())
    }

    /// Closes a desktop notification when dismissed on the phone or GUI.
    pub async fn close_from_remote(&self, endpoint_id: &str, notif_id: &str) -> Result<()> {
        let key = (endpoint_id.to_string(), notif_id.to_string());
        let desktop_id = {
            let mut maps = self.maps.lock().await;
            if let Some(id) = maps.by_remote.remove(&key) {
                maps.by_desktop.remove(&id);
                Some(id)
            } else {
                None
            }
        };
        self.recent
            .write()
            .await
            .retain(|n| !(n.endpoint_id == endpoint_id && n.notif_id == notif_id));

        if let Some(id) = desktop_id {
            let proxy = self.proxy().await?;
            let _: () = proxy.call("CloseNotification", &(id,)).await?;
        }
        Ok(())
    }

    pub async fn list_recent(&self) -> Vec<NotificationSummary> {
        self.recent.read().await.clone()
    }

    pub async fn clear_all(&self) -> Result<()> {
        let desktop_ids: Vec<u32> = {
            let mut maps = self.maps.lock().await;
            let ids: Vec<u32> = maps.by_desktop.keys().copied().collect();
            maps.by_desktop.clear();
            maps.by_remote.clear();
            ids
        };
        self.recent.write().await.clear();
        if let Ok(proxy) = self.proxy().await {
            for id in desktop_ids {
                let _ = proxy.call::<_, _, ()>("CloseNotification", &(id,)).await;
            }
        }
        Ok(())
    }

    async fn listen_signals(&self, tx: mpsc::UnboundedSender<DesktopNotifEvent>) -> Result<()> {
        let proxy = self.proxy().await?;
        let mut stream = proxy.receive_all_signals().await?;
        while let Some(msg) = stream.next().await {
            let header = msg.header();
            let member = header.member().map(|m| m.as_str()).unwrap_or("");
            match member {
                "NotificationReplied" => {
                    if let Ok((desktop_id, reply_text)) = msg.body().deserialize::<(u32, String)>()
                        && let Some((endpoint_id, notif_id)) =
                            self.maps.lock().await.by_desktop.get(&desktop_id).cloned()
                    {
                        let _ = tx.send(DesktopNotifEvent::Replied {
                            endpoint_id,
                            notif_id,
                            reply_text,
                        });
                    }
                }
                "ActionInvoked" => {
                    if let Ok((desktop_id, action)) = msg.body().deserialize::<(u32, String)>() {
                        if let Some(call_path) = {
                            let mut maps = self.maps.lock().await;
                            let path = maps.call_by_desktop.remove(&desktop_id);
                            if let Some(ref cp) = path {
                                maps.call_by_path.remove(cp);
                            }
                            path
                        } {
                            let _ = proxy
                                .call::<_, _, ()>("CloseNotification", &(desktop_id,))
                                .await;
                            if action == "answer" || action == "reject" {
                                let _ =
                                    tx.send(DesktopNotifEvent::CallAction { call_path, action });
                            }
                        } else if action == "dismiss"
                            && let Some((endpoint_id, notif_id)) =
                                self.take_by_desktop(desktop_id).await
                        {
                            let _ = proxy
                                .call::<_, _, ()>("CloseNotification", &(desktop_id,))
                                .await;
                            let _ = tx.send(DesktopNotifEvent::Dismissed {
                                endpoint_id,
                                notif_id,
                            });
                        }
                    }
                }
                "NotificationClosed" => {
                    if let Ok((desktop_id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                        {
                            let mut maps = self.maps.lock().await;
                            if let Some(cp) = maps.call_by_desktop.remove(&desktop_id) {
                                maps.call_by_path.remove(&cp);
                            }
                        }
                        if let Some((endpoint_id, notif_id)) =
                            self.take_by_desktop(desktop_id).await
                        {
                            let _ = tx.send(DesktopNotifEvent::Dismissed {
                                endpoint_id,
                                notif_id,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    async fn take_by_desktop(&self, desktop_id: u32) -> Option<(String, String)> {
        let removed = {
            let mut maps = self.maps.lock().await;
            let entry = maps.by_desktop.remove(&desktop_id);
            if let Some(ref k) = entry {
                maps.by_remote.remove(k);
            }
            entry
        };
        if let Some((ref ep, ref nid)) = removed {
            self.recent
                .write()
                .await
                .retain(|n| !(n.endpoint_id == *ep && n.notif_id == *nid));
        }
        removed
    }
}
