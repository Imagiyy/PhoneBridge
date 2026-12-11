//! MPRIS D-Bus observer and controller for desktop media players.

use std::collections::HashMap;

use anyhow::Result;
use phonebridge_core::ipc::MediaSummary;
use zbus::{Connection, OwnedVariant, Proxy};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

async fn list_player_names(conn: &Connection) -> Result<Vec<String>> {
    let dbus = Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await?;
    let names: Vec<String> = dbus.call("ListNames", &()).await?;
    Ok(names
        .into_iter()
        .filter(|n| n.starts_with(MPRIS_PREFIX))
        .collect())
}

/// Returns the active desktop MPRIS media player state, if any player is running.
pub async fn get_desktop_media(conn: &Connection) -> Option<MediaSummary> {
    let names = list_player_names(conn).await.ok()?;
    let mut fallback: Option<MediaSummary> = None;

    for bus_name in names {
        let Ok(player) = Proxy::new(conn, bus_name.as_str(), PLAYER_PATH, PLAYER_IFACE).await else {
            continue;
        };
        let status: String = player
            .get_property("PlaybackStatus")
            .await
            .unwrap_or_else(|_| "Stopped".into());
        let playing = status == "Playing";

        let meta: HashMap<String, OwnedVariant> =
            player.get_property("Metadata").await.unwrap_or_default();
        let title = meta_string(&meta, "xesam:title").unwrap_or_default();
        let artist = meta_artists(&meta).unwrap_or_default();
        let album = meta_string(&meta, "xesam:album").unwrap_or_default();
        let duration_us = meta_i64(&meta, "mpris:length").unwrap_or(0);
        let pos_us: i64 = player.get_property("Position").await.unwrap_or(0);

        let summary = MediaSummary {
            source: "desktop".into(),
            player_name: bus_name.trim_start_matches(MPRIS_PREFIX).to_string(),
            title,
            artist,
            album,
            playing,
            position_ms: pos_us / 1000,
            duration_ms: duration_us / 1000,
        };
        if playing {
            return Some(summary);
        }
        if fallback.is_none() {
            fallback = Some(summary);
        }
    }
    fallback
}

/// Sends a playback action (`play`, `pause`, `play_pause`, `next`, `previous`, `stop`) to desktop MPRIS.
pub async fn control_desktop_media(conn: &Connection, action: &str) -> Result<bool> {
    let names = list_player_names(conn).await?;
    let method = match action {
        "play" => "Play",
        "pause" => "Pause",
        "play_pause" => "PlayPause",
        "next" => "Next",
        "previous" | "prev" => "Previous",
        "stop" => "Stop",
        _ => anyhow::bail!("unsupported media action: {action}"),
    };

    // Prefer a currently playing or paused player over an idle one.
    let mut target: Option<String> = None;
    for bus_name in &names {
        if let Ok(player) = Proxy::new(conn, bus_name.as_str(), PLAYER_PATH, PLAYER_IFACE).await {
            let status: String = player
                .get_property("PlaybackStatus")
                .await
                .unwrap_or_default();
            if status == "Playing" {
                target = Some(bus_name.clone());
                break;
            }
            if target.is_none() {
                target = Some(bus_name.clone());
            }
        }
    }

    let Some(bus_name) = target else {
        return Ok(false);
    };
    let player = Proxy::new(conn, bus_name.as_str(), PLAYER_PATH, PLAYER_IFACE).await?;
    let _: () = player.call(method, &()).await?;
    Ok(true)
}

fn meta_string(meta: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
    meta.get(key)
        .and_then(|v| String::try_from(v.clone()).ok())
}

fn meta_artists(meta: &HashMap<String, OwnedVariant>) -> Option<String> {
    let v = meta.get("xesam:artist")?;
    Vec::<String>::try_from(v.clone())
        .ok()
        .map(|list| list.join(", "))
}

fn meta_i64(meta: &HashMap<String, OwnedVariant>, key: &str) -> Option<i64> {
    let v = meta.get(key)?;
    i64::try_from(v.clone())
        .ok()
        .or_else(|| u64::try_from(v.clone()).ok().map(|u| u as i64))
}

