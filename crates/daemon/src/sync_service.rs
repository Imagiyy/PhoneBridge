//! Phase 6 folder sync service + camera backup (driven by `DaemonState`).
//!
//! The daemon polls the phone's sync manifest, reconciles it against the
//! desktop folder with the `phonebridge-sync` engine, and executes the
//! resulting actions over the existing transfer protocol. A `SyncChanged`
//! envelope from the phone (file watcher) or a 15s timer triggers cycles.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use phonebridge_core::{
    Envelope, PROTOCOL_VERSION,
    pairing::now_unix_ms,
    proto::{
        Body, FsListResponse, FsManifest, FsMutateRequest, FsMutateResponse, FsReadResponse,
        FsRoot, FsStatResponse, FsWriteResponse, SyncEntry as ProtoSyncEntry,
    },
    transfer::compute_blake3_file_async,
};
use phonebridge_sync::{
    Action, FileRecord, Side, join_rel, reconcile, scan_dir_with_cache, synced_record,
    synced_tombstone,
};
use tracing::{info, warn};

use crate::daemon::DaemonState;

pub(crate) enum FsResponse {
    List(FsListResponse),
    Stat(FsStatResponse),
    Read(FsReadResponse),
    Mutate(FsMutateResponse),
    Write(FsWriteResponse),
    Manifest(FsManifest),
}

pub async fn mount_phone(state: Arc<DaemonState>) -> Result<()> {
    state.mount_phone().await
}

pub async fn unmount_phone(state: Arc<DaemonState>) -> Result<()> {
    state.unmount_phone().await
}

pub async fn sync_loop(state: Arc<DaemonState>) {
    loop {
        if let Err(err) = run_sync_cycle(&state).await {
            warn!("sync cycle failed: {err}");
            state.set_sync_error(Some(err.to_string())).await;
        } else {
            state.set_sync_error(None).await;
        }
        let notify = state.sync_notify_ref();
        tokio::select! {
            _ = notify.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(15)) => {}
        }
    }
}

async fn run_sync_cycle(state: &Arc<DaemonState>) -> Result<()> {
    let Some(peer_id) = state.connected_fs_peer().await else {
        if crate::fuse_mount::is_mounted(state).await {
            let _ = crate::fuse_mount::unmount(state.clone()).await;
        }
        return Ok(());
    };
    do_sync(state, peer_id).await?;
    {
        let count = {
            let db_arc = state.sync_db();
            let db = db_arc.lock().expect("sync db lock");
            db.camera_index().map(|i| i.len()).unwrap_or(0)
        };
        state.touch_sync_status(count).await;
    }
    do_camera_backup(state, peer_id).await.ok();
    if !state
        .mount_suppressed_flag()
        .load(std::sync::atomic::Ordering::Relaxed)
        && !crate::fuse_mount::is_mounted(state).await
        && let Err(err) = crate::fuse_mount::mount(state.clone()).await
    {
        warn!("phone mount failed: {err}");
    }
    Ok(())
}

fn records_from_manifest(entries: Vec<ProtoSyncEntry>) -> HashMap<String, FileRecord> {
    entries
        .into_iter()
        .map(|e| {
            (
                e.rel_path.clone(),
                FileRecord {
                    rel_path: e.rel_path,
                    size: e.size,
                    mtime_ms: e.mtime_ms,
                    blake3: hex::encode(&e.blake3),
                    vector: e.vector.into_iter().collect(),
                    tombstone: e.tombstone,
                },
            )
        })
        .collect()
}

async fn manifest_req(
    state: &Arc<DaemonState>,
    peer_id: EndpointId,
    root: i32,
) -> Result<Vec<ProtoSyncEntry>> {
    let resp = state
        .fs_request(
            peer_id,
            Body::FsManifestRequest(phonebridge_core::proto::FsManifestRequest { root }),
            20,
        )
        .await?;
    match resp {
        FsResponse::Manifest(m) if !m.error.is_empty() => bail!("{}", m.error),
        FsResponse::Manifest(m) => Ok(m.entries),
        _ => bail!("unexpected manifest response"),
    }
}

async fn mutate_req(
    state: &Arc<DaemonState>,
    peer_id: EndpointId,
    kind: i32,
    path: &str,
    target: &str,
) -> Result<FsMutateResponse> {
    let resp = state
        .fs_request(
            peer_id,
            Body::FsMutateRequest(FsMutateRequest {
                kind,
                path: path.to_string(),
                target_path: target.to_string(),
                size: 0,
                mtime_ms: 0,
            }),
            10,
        )
        .await?;
    match resp {
        FsResponse::Mutate(r) => Ok(r),
        _ => bail!("unexpected mutate response"),
    }
}

fn trash_dest(root: &Path, rel: &str) -> PathBuf {
    let flat = rel.replace('/', "_");
    root.join(".phonebridge-trash")
        .join(format!("{}-{flat}", now_unix_ms()))
}

fn trash_local(root: &Path, rel: &str) -> Result<()> {
    let src = join_rel(root, rel);
    if !src.is_file() {
        return Ok(());
    }
    let dst = trash_dest(root, rel);
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(&src, &dst)?;
    Ok(())
}

fn rename_local(root: &Path, from: &str, to: &str) -> Result<()> {
    let src = join_rel(root, from);
    let dst = join_rel(root, to);
    if dst.is_file() {
        trash_local(root, to)?;
    }
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    if src.exists() {
        std::fs::rename(&src, &dst)?;
    }
    Ok(())
}

/// Pulls a remote file to the desktop sync root (at `save_as` or `rel`),
/// waiting until the transferred file verifies against the expected hash.
async fn pull_to_sync(
    state: &Arc<DaemonState>,
    peer_id: EndpointId,
    rel: &str,
    save_as: &str,
    expected_size: u64,
    expected_blake3_hex: &str,
) -> Result<PathBuf> {
    // Fail fast if the source vanished between manifest and pull.
    match state
        .fs_request(
            peer_id,
            Body::FsStatRequest(phonebridge_core::proto::FsStatRequest {
                path: rel.to_string(),
            }),
            5,
        )
        .await
    {
        Ok(FsResponse::Stat(s)) if s.exists => {}
        _ => bail!("pull source missing: {rel}"),
    }
    let dest_rel = if save_as.is_empty() { rel } else { save_as };
    let dest = join_rel(&state.sync_root(), dest_rel);
    let link = state.get_or_connect_link(state, peer_id).await?;
    let msg_id = state.alloc_msg_id();
    let env = Envelope {
        version: PROTOCOL_VERSION,
        id: msg_id,
        reply_to: 0,
        body: Some(Body::FsPullRequest(
            phonebridge_core::proto::FsPullRequest {
                root: FsRoot::Sync as i32,
                rel_path: rel.to_string(),
                save_as: save_as.to_string(),
            },
        )),
    };
    link.send_envelope(&env).await?;
    let timeout = Duration::from_secs((30 + expected_size / 1_000_000 * 15).min(600));
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(meta) = std::fs::metadata(&dest)
            && meta.len() == expected_size
        {
            if expected_blake3_hex.is_empty() {
                return Ok(dest);
            }
            if let Ok((hash, _)) = compute_blake3_file_async(dest.clone()).await
                && hex::encode(hash) == expected_blake3_hex
            {
                return Ok(dest);
            }
        }
        if tokio::time::Instant::now() > deadline {
            bail!("pull of {rel} timed out");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn execute_action(
    state: &Arc<DaemonState>,
    peer_id: EndpointId,
    action: Action,
    local: &HashMap<String, FileRecord>,
    remote: &HashMap<String, FileRecord>,
) -> Result<()> {
    let root = state.sync_root();
    let db = state.sync_db();
    let record = |rec: &FileRecord| -> Result<()> {
        let db = db.lock().expect("sync db lock");
        db.record(rec)
    };
    match action {
        Action::Push { path } => {
            let _ = mutate_req(state, peer_id, 2, &path, "").await; // trash remote old
            let src = join_rel(&root, &path);
            let tid =
                DaemonState::start_file_send_rel(state.clone(), peer_id, src, path.clone()).await?;
            state.wait_transfer(&tid, 600).await?;
            record(&synced_record(local.get(&path).unwrap(), remote.get(&path)))?;
        }
        Action::Pull { path } => {
            let r = remote.get(&path).unwrap().clone();
            trash_local(&root, &path)?;
            pull_to_sync(state, peer_id, &path, "", r.size, &r.blake3).await?;
            record(&synced_record(&r, local.get(&path)))?;
        }
        Action::DeleteRemote { path } => {
            let t = synced_tombstone(local.get(&path).unwrap(), remote.get(&path));
            mutate_req(state, peer_id, 2, &path, "").await?;
            record(&t)?;
        }
        Action::DeleteLocal { path } => {
            let t = synced_tombstone(remote.get(&path).unwrap(), local.get(&path));
            trash_local(&root, &path)?;
            record(&t)?;
        }
        Action::RenameRemote { from, to } => {
            mutate_req(state, peer_id, 3, &from, &to).await?;
            let winner = local.get(&to).unwrap();
            let rec = synced_record(winner, local.get(&from));
            {
                let db = db.lock().expect("sync db lock");
                db.remove_record(&from)?;
                db.record(&rec)?;
            }
        }
        Action::RenameLocal { from, to } => {
            rename_local(&root, &from, &to)?;
            let winner = remote.get(&to).unwrap();
            let rec = synced_record(winner, remote.get(&from));
            {
                let db = db.lock().expect("sync db lock");
                db.remove_record(&from)?;
                db.record(&rec)?;
            }
        }
        Action::Conflict {
            path,
            winner,
            conflict_path,
        } => {
            let local_rec = local.get(&path).unwrap().clone();
            let remote_rec = remote.get(&path).unwrap().clone();
            match winner {
                Side::Local => {
                    // Loser (remote) preserved at conflict path on both sides.
                    pull_to_sync(
                        state,
                        peer_id,
                        &path,
                        &conflict_path,
                        remote_rec.size,
                        &remote_rec.blake3,
                    )
                    .await?;
                    let conflict_src = join_rel(&root, &conflict_path);
                    let tid = DaemonState::start_file_send_rel(
                        state.clone(),
                        peer_id,
                        conflict_src,
                        conflict_path.clone(),
                    )
                    .await?;
                    state.wait_transfer(&tid, 600).await?;
                    // Winner takes the main path remotely.
                    let src = join_rel(&root, &path);
                    let tid =
                        DaemonState::start_file_send_rel(state.clone(), peer_id, src, path.clone())
                            .await?;
                    state.wait_transfer(&tid, 600).await?;
                }
                Side::Remote => {
                    // Loser (local) preserved at conflict path on both sides.
                    let loser_src = join_rel(&root, &path);
                    let conflict_local = join_rel(&root, &conflict_path);
                    if let Some(p) = conflict_local.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    std::fs::copy(&loser_src, &conflict_local)?;
                    let tid = DaemonState::start_file_send_rel(
                        state.clone(),
                        peer_id,
                        conflict_local,
                        conflict_path.clone(),
                    )
                    .await?;
                    state.wait_transfer(&tid, 600).await?;
                    // Winner takes the main path locally.
                    pull_to_sync(
                        state,
                        peer_id,
                        &path,
                        "",
                        remote_rec.size,
                        &remote_rec.blake3,
                    )
                    .await?;
                }
            }
            record(&synced_record(
                if matches!(winner, Side::Local) {
                    &local_rec
                } else {
                    &remote_rec
                },
                Some(if matches!(winner, Side::Local) {
                    &remote_rec
                } else {
                    &local_rec
                }),
            ))?;
            let mut conflict_rec = synced_record(
                if matches!(winner, Side::Local) {
                    &remote_rec
                } else {
                    &local_rec
                },
                Some(if matches!(winner, Side::Local) {
                    &local_rec
                } else {
                    &remote_rec
                }),
            );
            conflict_rec.rel_path = conflict_path;
            record(&conflict_rec)?;
        }
        Action::RecordBoth { path } => {
            if let (Some(l), Some(r)) = (local.get(&path), remote.get(&path)) {
                if l.tombstone || r.tombstone {
                    record(&synced_tombstone(l, Some(r)))?;
                } else {
                    record(&synced_record(l, Some(r)))?;
                }
            }
        }
    }
    Ok(())
}

async fn do_sync(state: &Arc<DaemonState>, peer_id: EndpointId) -> Result<()> {
    let root = state.sync_root();
    std::fs::create_dir_all(&root)?;
    let known = {
        let db_arc = state.sync_db();
        let db = db_arc.lock().expect("sync db lock");
        db.records().unwrap_or_default()
    };
    let scan = tokio::task::spawn_blocking({
        let root = root.clone();
        move || scan_dir_with_cache(&root, &known)
    })
    .await
    .context("local scan task failed")??;
    let local_records = {
        let db_arc = state.sync_db();
        let db = db_arc.lock().expect("sync db lock");
        db.observe_scan(&scan)?;
        db.records()?
    };
    let manifest = manifest_req(state, peer_id, FsRoot::Sync as i32).await?;
    let remote_records = records_from_manifest(manifest);
    let my_id = state.endpoint_id().to_string();
    let peer_str = peer_id.to_string();
    let actions = reconcile(&local_records, &remote_records, &my_id, &peer_str);
    info!(
        "sync cycle: {} local, {} remote, {} actions",
        local_records.len(),
        remote_records.len(),
        actions.len()
    );
    for action in actions {
        if let Err(err) =
            execute_action(state, peer_id, action, &local_records, &remote_records).await
        {
            warn!("sync action failed: {err}");
        }
    }
    Ok(())
}

async fn do_camera_backup(state: &Arc<DaemonState>, peer_id: EndpointId) -> Result<()> {
    let entries = match manifest_req(state, peer_id, FsRoot::Camera as i32).await {
        Ok(v) if !v.is_empty() => v,
        _ => state.camera_manifest_latest().await,
    };
    let cam_dir = state.camera_backup_dir();
    std::fs::create_dir_all(&cam_dir)?;
    let index = {
        let db = state.sync_db();
        let db = db.lock().expect("sync db lock");
        db.camera_index()?
    };
    let mut backed_up = index.len();
    let mut pulled_this_cycle = 0usize;
    for entry in entries {
        // Bound each cycle so folder sync stays responsive while a large
        // camera backlog drains over successive cycles.
        if pulled_this_cycle >= 25 {
            break;
        }
        let name = entry.rel_path.clone();
        let known = index.get(&name);
        if let Some(&(size, mtime, _)) = known
            && size == entry.size
            && mtime == entry.mtime_ms
        {
            continue;
        }
        // Pull via camera root; receiver strips the "camera/" prefix the
        // phone adds when offering (see handleCameraPull in Kotlin).
        let link = state.get_or_connect_link(state, peer_id).await?;
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id: state.alloc_msg_id(),
            reply_to: 0,
            body: Some(Body::FsPullRequest(
                phonebridge_core::proto::FsPullRequest {
                    root: FsRoot::Camera as i32,
                    rel_path: name.clone(),
                    save_as: String::new(),
                },
            )),
        };
        link.send_envelope(&env).await?;
        let dest = cam_dir.join(&name);
        let mut done = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
        while tokio::time::Instant::now() < deadline {
            if let Ok(meta) = std::fs::metadata(&dest)
                && meta.len() == entry.size
                && entry.size > 0
            {
                done = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if done {
            let (hash, _) = compute_blake3_file_async(dest.clone()).await?;
            let db = state.sync_db();
            let db = db.lock().expect("sync db lock");
            db.camera_upsert(&name, entry.size, entry.mtime_ms, &hex::encode(hash))?;
            backed_up += 1;
            pulled_this_cycle += 1;
        }
    }
    state.touch_sync_status(backed_up).await;
    Ok(())
}
