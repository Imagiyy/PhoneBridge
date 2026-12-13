//! `phoned` — PhoneBridge Linux background daemon.

mod audio_routing;
mod clipboard_wayland;
mod commands;
mod daemon;
mod doctor;
mod fuse_mount;
mod input_wayland;
mod keystore;
mod mirror;
mod mpris;
mod notifications;
mod store;
mod sync_service;
mod telephony;

use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use clap::Parser;
use phonebridge_core::DeviceIdentity;
use tracing_subscriber::EnvFilter;

use crate::{daemon::DaemonState, keystore::load_or_create_secret_service_identity, store::DeviceStore};

#[derive(Debug, Parser)]
#[command(name = "phoned", about = "PhoneBridge background daemon")]
struct Args {
    /// Override state directory (default: $XDG_CONFIG_HOME/phonebridge)
    #[arg(long)]
    state_dir: Option<PathBuf>,

    /// Override Unix IPC socket path (default: $XDG_RUNTIME_DIR/phonebridge/phoned.sock)
    #[arg(long)]
    socket: Option<PathBuf>,

    /// Override received files directory (default: ~/Downloads/PhoneBridge)
    #[arg(long)]
    downloads_dir: Option<PathBuf>,

    /// Use an in-memory ephemeral identity instead of Secret Service (testing only)
    #[arg(long)]
    ephemeral: bool,
}

fn default_state_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("phonebridge");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".config/phonebridge")
}

fn default_socket_path() -> PathBuf {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        if !rt.is_empty() {
            return PathBuf::from(rt).join("phonebridge/phoned.sock");
        }
    }
    PathBuf::from("/tmp/phonebridge-phoned.sock")
}

fn default_downloads_dir() -> PathBuf {
    if let Ok(dl) = std::env::var("XDG_DOWNLOAD_DIR") {
        if !dl.is_empty() {
            return PathBuf::from(dl).join("PhoneBridge");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join("Downloads/PhoneBridge")
}

fn local_hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "linux-desktop".into())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("phoned=info".parse()?))
        .init();

    let args = Args::parse();
    let state_dir = args.state_dir.unwrap_or_else(default_state_dir);
    let sock_path = args.socket.unwrap_or_else(default_socket_path);
    let downloads_dir = args.downloads_dir.unwrap_or_else(default_downloads_dir);

    let identity = if args.ephemeral {
        DeviceIdentity::generate()
    } else {
        load_or_create_secret_service_identity().await?
    };

    let store = Arc::new(DeviceStore::open(&state_dir)?);
    let (state, notif_rx, clip_rx, tel_rx, media_audio_rx) = DaemonState::new(
        identity,
        local_hostname(),
        store,
        downloads_dir,
        state_dir,
    )
    .await?;
    state
        .run(&sock_path, notif_rx, clip_rx, tel_rx, media_audio_rx)
        .await
}
