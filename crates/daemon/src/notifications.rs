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
}

#[derive(Clone)]
struct NotifMaps {
    by_remote: HashMap<(String, String), u32>,
    by_desktop: HashMap<u32, (String, String)>,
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
    ) -> Result<()> {
        let key = (endpoint_id.to_string(), post.notif_id.clone());
        let replace_id = self
            .maps
            .lock()
            .await
            .by_remote
            .get(&key)
            .copied()
            .unwrap_or(0);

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

        let proxy = self.proxy().await?;
        let desktop_id: u32 = proxy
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
            .await?;

        {
            let mut maps = self.maps.lock().await;
            maps.by_remote.insert(key, desktop_id);
            maps.by_desktop
                .insert(desktop_id, (endpoint_id.to_string(), post.notif_id.clone()));
        }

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
        let mut recent = self.recent.write().await;
        recent.retain(|n| !(n.endpoint_id == endpoint_id && n.notif_id == post.notif_id));
        recent.insert(0, item);
        if recent.len() > 50 {
            recent.truncate(50);
        }
        Ok(())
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
                &("PhoneBridge", 0u32, "phone", title, body, empty_actions, hints, 5000i32),
            )
            .await?;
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

    async fn listen_signals(
        &self,
        tx: mpsc::UnboundedSender<DesktopNotifEvent>,
    ) -> Result<()> {
        let proxy = self.proxy().await?;
        let mut stream = proxy.receive_all_signals().await?;
        while let Some(msg) = stream.next().await {
            let header = msg.header();
            let member = header.member().map(|m| m.as_str()).unwrap_or("");
            match member {
                "NotificationReplied" => {
                    if let Ok((desktop_id, reply_text)) = msg.body().deserialize::<(u32, String)>() {
                        if let Some((endpoint_id, notif_id)) =
                            self.maps.lock().await.by_desktop.get(&desktop_id).cloned()
                        {
                            let _ = tx.send(DesktopNotifEvent::Replied {
                                endpoint_id,
                                notif_id,
                                reply_text,
                            });
                        }
                    }
                }
                "ActionInvoked" => {
                    if let Ok((desktop_id, action)) = msg.body().deserialize::<(u32, String)>() {
                        if action == "dismiss" {
                            if let Some((endpoint_id, notif_id)) =
                                self.take_by_desktop(desktop_id).await
                            {
                                let _ = proxy.call::<_, _, ()>("CloseNotification", &(desktop_id,)).await;
                                let _ = tx.send(DesktopNotifEvent::Dismissed {
                                    endpoint_id,
                                    notif_id,
                                });
                            }
                        }
                    }
                }
                "NotificationClosed" => {
                    if let Ok((desktop_id, _reason)) = msg.body().deserialize::<(u32, u32)>() {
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

