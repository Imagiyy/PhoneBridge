//! SQLite persistence for paired devices, capability flags, and revocation.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::Mutex,
};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use iroh::EndpointId;
use phonebridge_core::{
    Capabilities, PairedDevice, PeerTrustStore,
    pairing::StoredDeviceKind,
};
use rusqlite::{Connection, OptionalExtension, params};

/// Thread-safe SQLite store for paired devices.
pub struct DeviceStore {
    conn: Mutex<Connection>,
}

impl DeviceStore {
    /// Opens (or initializes) `devices.db` inside `state_dir` with `0700`/`0600` permissions.
    pub fn open(state_dir: &Path) -> Result<Self> {
        fs::create_dir_all(state_dir).with_context(|| format!("create {}", state_dir.display()))?;
        fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700))?;

        let db_path = state_dir.join("devices.db");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("open {}", db_path.display()))?;
        if db_path.exists() {
            fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600))?;
        }

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS devices (
                endpoint_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind TEXT NOT NULL,
                x25519_pub BLOB NOT NULL,
                paired_at_unix_ms INTEGER NOT NULL,
                revoked INTEGER NOT NULL DEFAULT 0,
                capabilities_json TEXT NOT NULL
            );",
        )?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Inserts or updates a paired device record.
    pub fn upsert(&self, device: &PairedDevice) -> Result<()> {
        let kind_str = kind_to_str(device.kind);
        let caps_json = serde_json::to_string(&device.capabilities)?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO devices (endpoint_id, name, kind, x25519_pub, paired_at_unix_ms, revoked, capabilities_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(endpoint_id) DO UPDATE SET
               name = excluded.name,
               kind = excluded.kind,
               x25519_pub = excluded.x25519_pub,
               paired_at_unix_ms = excluded.paired_at_unix_ms,
               revoked = excluded.revoked,
               capabilities_json = excluded.capabilities_json",
            params![
                device.endpoint_id,
                device.name,
                kind_str,
                device.x25519_pub.as_slice(),
                device.paired_at_unix_ms as i64,
                i32::from(device.revoked),
                caps_json,
            ],
        )?;
        Ok(())
    }

    /// Lists all known devices (both active and revoked).
    pub fn list(&self) -> Result<Vec<PairedDevice>> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT endpoint_id, name, kind, x25519_pub, paired_at_unix_ms, revoked, capabilities_json
             FROM devices ORDER BY paired_at_unix_ms ASC",
        )?;
        let rows = stmt.query_map([], row_to_device)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Fetches a single device by `endpoint_id`.
    pub fn get(&self, endpoint_id: &str) -> Result<Option<PairedDevice>> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT endpoint_id, name, kind, x25519_pub, paired_at_unix_ms, revoked, capabilities_json
             FROM devices WHERE endpoint_id = ?1",
        )?;
        Ok(stmt.query_row(params![endpoint_id], row_to_device).optional()?)
    }

    /// Marks a paired device as revoked so every transport rejects it.
    pub fn revoke(&self, endpoint_id: &str) -> Result<bool> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE devices SET revoked = 1 WHERE endpoint_id = ?1",
            params![endpoint_id],
        )?;
        Ok(changed > 0)
    }

    /// Updates a named capability flag on a paired device.
    pub fn set_capability(&self, endpoint_id: &str, cap: &str, enabled: bool) -> Result<()> {
        let mut dev = self
            .get(endpoint_id)?
            .ok_or_else(|| anyhow::anyhow!("unknown device {endpoint_id}"))?;
        match cap {
            "ping" => dev.capabilities.ping = enabled,
            "battery" => dev.capabilities.battery = enabled,
            "notifications" => dev.capabilities.notifications = enabled,
            "media_control" => dev.capabilities.media_control = enabled,
            "find_phone" => dev.capabilities.find_phone = enabled,
            "clipboard" => dev.capabilities.clipboard = enabled,
            "remote_input" => dev.capabilities.remote_input = enabled,
            "screen_mirror" => dev.capabilities.screen_mirror = enabled,
            "file_transfer" => dev.capabilities.file_transfer = enabled,
            "filesystem_mount" => dev.capabilities.filesystem_mount = enabled,
            "calls" => dev.capabilities.calls = enabled,
            "sms" => dev.capabilities.sms = enabled,
            "remote_commands" => dev.capabilities.remote_commands = enabled,
            "adb_tunnel" => dev.capabilities.adb_tunnel = enabled,
            _ => bail!("unknown capability '{cap}'"),
        }
        self.upsert(&dev)
    }
}

#[async_trait]
impl PeerTrustStore for DeviceStore {
    async fn is_trusted(&self, peer: &EndpointId) -> bool {
        let id = peer.to_string();
        match self.get(&id) {
            Ok(Some(dev)) => !dev.revoked,
            _ => false,
        }
    }
}

fn kind_to_str(kind: StoredDeviceKind) -> &'static str {
    match kind {
        StoredDeviceKind::Linux => "linux",
        StoredDeviceKind::Android => "android",
        StoredDeviceKind::Unspecified => "unspecified",
    }
}

fn str_to_kind(raw: &str) -> StoredDeviceKind {
    match raw {
        "linux" => StoredDeviceKind::Linux,
        "android" => StoredDeviceKind::Android,
        _ => StoredDeviceKind::Unspecified,
    }
}

fn row_to_device(row: &rusqlite::Row<'_>) -> rusqlite::Result<PairedDevice> {
    let endpoint_id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind_str: String = row.get(2)?;
    let x_blob: Vec<u8> = row.get(3)?;
    let paired_at: i64 = row.get(4)?;
    let revoked_int: i32 = row.get(5)?;
    let caps_json: String = row.get(6)?;

    let x25519_pub: [u8; 32] = x_blob.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(3, "x25519_pub".into(), rusqlite::types::Type::Blob)
    })?;
    let capabilities: Capabilities = serde_json::from_str(&caps_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(PairedDevice {
        endpoint_id,
        name,
        kind: str_to_kind(&kind_str),
        x25519_pub,
        paired_at_unix_ms: paired_at.max(0) as u64,
        revoked: revoked_int != 0,
        capabilities,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use phonebridge_core::DeviceIdentity;

    #[tokio::test]
    async fn stores_revokes_and_checks_trust() {
        let dir = tempfile::tempdir().unwrap();
        let store = DeviceStore::open(dir.path()).unwrap();
        let id = DeviceIdentity::generate();
        let peer_id = id.endpoint_id();

        assert!(!store.is_trusted(&peer_id).await);

        let dev = PairedDevice {
            endpoint_id: peer_id.to_string(),
            name: "poco".into(),
            kind: StoredDeviceKind::Android,
            x25519_pub: id.x25519_public(),
            paired_at_unix_ms: 1000,
            revoked: false,
            capabilities: Capabilities::default(),
        };
        store.upsert(&dev).unwrap();
        assert!(store.is_trusted(&peer_id).await);

        store
            .set_capability(&dev.endpoint_id, "clipboard", true)
            .unwrap();
        let updated = store.get(&dev.endpoint_id).unwrap().unwrap();
        assert!(updated.capabilities.clipboard);

        assert!(store.revoke(&dev.endpoint_id).unwrap());
        assert!(!store.is_trusted(&peer_id).await);
    }
}

