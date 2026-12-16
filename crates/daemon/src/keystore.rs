//! Secret Service identity storage using `oo7` (`org.freedesktop.secrets`),
//! with a `0600` local keyfile fallback when Secret Service is unavailable.

use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

use anyhow::{Context, Result};
use oo7::{Keyring, Secret};
use phonebridge_core::DeviceIdentity;
use tracing::warn;
use zeroize::Zeroizing;

const ITEM_LABEL: &str = "PhoneBridge Device Identity";
const ATTR_APP: (&str, &str) = ("app", "phonebridge");
const ATTR_KIND: (&str, &str) = ("kind", "device_identity");
const KEYFILE_NAME: &str = "device_identity.key";

/// Loads the persistent [`DeviceIdentity`] from Secret Service, falling back to
/// `state_dir/device_identity.key` (`0600`) if Secret Service is unavailable.
pub async fn load_or_create_identity(state_dir: &Path) -> Result<DeviceIdentity> {
    match load_or_create_secret_service_identity().await {
        Ok(id) => Ok(id),
        Err(err) => {
            warn!(
                "Secret Service unavailable ({err:#}); using local keyfile in {}",
                state_dir.display()
            );
            load_or_create_file_identity(state_dir)
        }
    }
}

fn load_or_create_file_identity(state_dir: &Path) -> Result<DeviceIdentity> {
    fs::create_dir_all(state_dir)
        .with_context(|| format!("failed to create state dir {}", state_dir.display()))?;
    let path = state_dir.join(KEYFILE_NAME);
    if path.exists() {
        let raw = Zeroizing::new(
            fs::read(&path)
                .with_context(|| format!("failed to read identity keyfile {}", path.display()))?,
        );
        return DeviceIdentity::from_secret_blob(&raw)
            .map_err(|e| anyhow::anyhow!("invalid stored device identity: {e}"));
    }

    let identity = DeviceIdentity::generate();
    let blob = Zeroizing::new(identity.to_secret_blob());
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("failed to create identity keyfile {}", path.display()))?;
    file.write_all(blob.as_slice())?;
    file.sync_all()?;
    Ok(identity)
}

/// Loads the persistent [`DeviceIdentity`] from Secret Service, or generates and stores one.
pub async fn load_or_create_secret_service_identity() -> Result<DeviceIdentity> {
    let keyring = Keyring::new()
        .await
        .context("failed to connect to org.freedesktop.secrets Secret Service")?;
    if keyring.is_locked().await.unwrap_or(false) {
        keyring
            .unlock()
            .await
            .context("failed to unlock Secret Service keyring")?;
    }

    let attrs = [ATTR_APP, ATTR_KIND];
    let items = keyring
        .search_items(&attrs)
        .await
        .context("failed to query Secret Service")?;

    if let Some(item) = items.into_iter().next() {
        if item.is_locked().await.unwrap_or(false) {
            item.unlock().await?;
        }
        let secret = item
            .secret()
            .await
            .context("failed to read identity secret")?;
        let raw = Zeroizing::new(secret.as_bytes().to_vec());
        return DeviceIdentity::from_secret_blob(&raw)
            .map_err(|e| anyhow::anyhow!("invalid stored device identity: {e}"));
    }

    let identity = DeviceIdentity::generate();
    let blob = Zeroizing::new(identity.to_secret_blob());
    keyring
        .create_item(ITEM_LABEL, &attrs, Secret::blob(blob.as_slice()), true)
        .await
        .context("failed to store device identity in Secret Service")?;
    Ok(identity)
}
