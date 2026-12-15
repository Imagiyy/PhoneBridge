//! Phase 6 FUSE mount of the phone's sync folder.
//!
//! Every filesystem operation is a bounded request to the phone
//! (5s timeout): if the phone drops off the network, operations fail with
//! `EIO` immediately instead of hanging the file manager.

use std::{
    collections::HashMap,
    ffi::OsStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use fuser::{
    BackgroundSession, Config, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags,
    Generation, INodeNo, LockOwner, MountOption, OpenFlags, ReplyAttr, ReplyCreate, ReplyData,
    ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyWrite, Request, TimeOrNow, WriteFlags,
};
use iroh::EndpointId;
use phonebridge_core::proto::{
    Body, FsListRequest, FsMutateRequest, FsReadRequest, FsStatRequest, FsWriteRequest,
};
use tracing::warn;

use crate::daemon::DaemonState;
use crate::sync_service::FsResponse;

const TTL: Duration = Duration::from_secs(2);
const OP_TIMEOUT: u64 = 5;

pub struct MountHandle {
    session: BackgroundSession,
    pub mountpoint: std::path::PathBuf,
}

fn mountpoint_for(state: &DaemonState) -> std::path::PathBuf {
    // Mount at ~/PhoneBridge (desktop home).
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return std::path::PathBuf::from(home).join("PhoneBridge");
    }
    if let Some(home) = state
        .sync_root()
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
    {
        return home.join("PhoneBridge");
    }
    state.sync_root().join("mnt")
}

pub async fn is_mounted(state: &Arc<DaemonState>) -> bool {
    state.phone_mount_slot().lock().await.is_some()
}

pub async fn mount(state: Arc<DaemonState>) -> Result<()> {
    if is_mounted(&state).await {
        return Ok(());
    }
    let peer_id = state
        .connected_fs_peer()
        .await
        .ok_or_else(|| anyhow::anyhow!("phone not connected (or filesystem_mount off)"))?;
    let mountpoint = mountpoint_for(&state);
    // Clear a stale mount left by a previous daemon process (its session is
    // dead; the mountpoint otherwise errors with ENOTCONN).
    let _ = std::process::Command::new("fusermount3")
        .args(["-uz", &mountpoint.to_string_lossy()])
        .status();
    std::fs::create_dir_all(&mountpoint)
        .with_context(|| format!("create mountpoint {}", mountpoint.display()))?;
    if std::fs::read_dir(&mountpoint)?.next().is_some() {
        bail!("mountpoint {} is not empty", mountpoint.display());
    }
    let fs = PhoneFs::new(state.clone(), peer_id);
    let mut cfg = Config::default();
    cfg.mount_options
        .push(MountOption::FSName("phonebridge".to_string()));
    let mp = mountpoint.clone();
    let session = tokio::task::spawn_blocking(move || fuser::spawn_mount(fs, &mp, &cfg))
        .await
        .context("mount task panicked")?
        .context("failed to mount phone filesystem")?;
    warn!("phone filesystem mounted at {}", mountpoint.display());
    state
        .set_mount_status(true, mountpoint.to_string_lossy().to_string())
        .await;
    *state.phone_mount_slot().lock().await = Some(MountHandle {
        session,
        mountpoint,
    });
    Ok(())
}

pub async fn unmount(state: Arc<DaemonState>) -> Result<()> {
    let handle = state.phone_mount_slot().lock().await.take();
    if let Some(handle) = handle {
        let mp = handle.mountpoint.clone();
        tokio::task::spawn_blocking(move || {
            drop(handle.session);
        })
        .await
        .ok();
        warn!("phone filesystem unmounted from {}", mp.display());
    }
    state.set_mount_status(false, String::new()).await;
    Ok(())
}

#[derive(Clone)]
struct CachedStat {
    exists: bool,
    is_dir: bool,
    size: u64,
    mtime_ms: i64,
}

struct PhoneFs {
    state: Arc<DaemonState>,
    peer_id: EndpointId,
    rt: tokio::runtime::Handle,
    uid: u32,
    gid: u32,
    inodes: Mutex<HashMap<u64, String>>,
    paths: Mutex<HashMap<String, u64>>,
    next_ino: AtomicU64,
    handles: Mutex<HashMap<u64, String>>,
    next_fh: AtomicU64,
    attr_cache: Mutex<HashMap<String, (Instant, CachedStat)>>,
}

impl PhoneFs {
    fn new(state: Arc<DaemonState>, peer_id: EndpointId) -> Self {
        let mut inodes = HashMap::new();
        inodes.insert(1u64, String::new());
        let mut paths = HashMap::new();
        paths.insert(String::new(), 1u64);
        Self {
            state,
            peer_id,
            rt: tokio::runtime::Handle::current(),
            uid: unsafe { nix::libc::getuid() },
            gid: unsafe { nix::libc::getgid() },
            inodes: Mutex::new(inodes),
            paths: Mutex::new(paths),
            next_ino: AtomicU64::new(2),
            handles: Mutex::new(HashMap::new()),
            next_fh: AtomicU64::new(1),
            attr_cache: Mutex::new(HashMap::new()),
        }
    }

    fn inode_for(&self, rel: &str) -> u64 {
        if let Some(ino) = self.paths.lock().unwrap().get(rel) {
            return *ino;
        }
        let ino = self.next_ino.fetch_add(1, Ordering::Relaxed);
        self.paths.lock().unwrap().insert(rel.to_string(), ino);
        self.inodes.lock().unwrap().insert(ino, rel.to_string());
        ino
    }

    fn path_for(&self, ino: INodeNo) -> Option<String> {
        self.inodes.lock().unwrap().get(&u64::from(ino)).cloned()
    }

    fn time_from_ms(ms: i64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
    }

    fn attr(&self, ino: INodeNo, stat: &CachedStat) -> FileAttr {
        FileAttr {
            ino,
            size: stat.size,
            blocks: stat.size.div_ceil(512),
            atime: Self::time_from_ms(stat.mtime_ms),
            mtime: Self::time_from_ms(stat.mtime_ms),
            ctime: Self::time_from_ms(stat.mtime_ms),
            crtime: UNIX_EPOCH,
            kind: if stat.is_dir {
                FileType::Directory
            } else {
                FileType::RegularFile
            },
            perm: if stat.is_dir { 0o755 } else { 0o644 },
            nlink: if stat.is_dir { 2 } else { 1 },
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            flags: 0,
            blksize: 512,
        }
    }

    fn errno_for(msg: &str) -> Errno {
        if msg.contains("not found") || msg.contains("No such") {
            Errno::ENOENT
        } else if msg.starts_with("permission denied") || msg.contains("Permission denied") {
            Errno::EACCES
        } else {
            Errno::EIO
        }
    }

    fn stat(&self, rel: &str, force: bool) -> Result<CachedStat, Errno> {
        if !force
            && let Some((at, stat)) = self.attr_cache.lock().unwrap().get(rel)
            && at.elapsed() < TTL
        {
            return Ok(stat.clone());
        }
        let state = self.state.clone();
        let peer = self.peer_id;
        let rel_owned = rel.to_string();
        let resp = self.rt.block_on(async move {
            state
                .fs_request(
                    peer,
                    Body::FsStatRequest(FsStatRequest { path: rel_owned }),
                    OP_TIMEOUT,
                )
                .await
        });
        match resp {
            Ok(FsResponse::Stat(r)) => {
                if !r.error.is_empty() {
                    warn!("fs stat {rel:?} error: {}", r.error);
                    return Err(Self::errno_for(&r.error));
                }
                let stat = CachedStat {
                    exists: r.exists,
                    is_dir: r.is_dir,
                    size: r.size,
                    mtime_ms: r.mtime_ms,
                };
                if !stat.exists {
                    return Err(Errno::ENOENT);
                }
                self.attr_cache
                    .lock()
                    .unwrap()
                    .insert(rel.to_string(), (Instant::now(), stat.clone()));
                Ok(stat)
            }
            Ok(other) => {
                warn!("fs stat {rel:?} unexpected response kind");
                let _ = other;
                Err(Errno::EIO)
            }
            Err(e) => {
                warn!("fs stat {rel:?} request failed: {e}");
                Err(Errno::EIO)
            }
        }
    }

    fn mutate(
        &self,
        kind: i32,
        rel: &str,
        target: &str,
        size: u64,
        mtime_ms: i64,
    ) -> Result<(), Errno> {
        let state = self.state.clone();
        let peer = self.peer_id;
        let req = FsMutateRequest {
            kind,
            path: rel.to_string(),
            target_path: target.to_string(),
            size,
            mtime_ms,
        };
        let resp = self.rt.block_on(async move {
            state
                .fs_request(peer, Body::FsMutateRequest(req), OP_TIMEOUT)
                .await
        });
        match resp {
            Ok(FsResponse::Mutate(r)) if r.ok => {
                self.attr_cache.lock().unwrap().remove(rel);
                if !target.is_empty() {
                    self.attr_cache.lock().unwrap().remove(target);
                }
                Ok(())
            }
            Ok(FsResponse::Mutate(r)) => Err(Self::errno_for(&r.error)),
            _ => Err(Errno::EIO),
        }
    }

    fn alloc_fh(&self, rel: &str) -> FileHandle {
        let fh = self.next_fh.fetch_add(1, Ordering::Relaxed);
        self.handles.lock().unwrap().insert(fh, rel.to_string());
        FileHandle(fh)
    }

    fn join_rel(parent: &str, name: &OsStr) -> Option<String> {
        let name = name.to_str()?;
        if parent.is_empty() {
            Some(name.to_string())
        } else {
            Some(format!("{parent}/{name}"))
        }
    }
}

impl Filesystem for PhoneFs {
    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(parent_path) = self.path_for(parent) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let Some(rel) = Self::join_rel(&parent_path, name) else {
            reply.error(Errno::EINVAL);
            return;
        };
        match self.stat(&rel, false) {
            Ok(stat) => {
                let ino = INodeNo(self.inode_for(&rel));
                reply.entry(&TTL, &self.attr(ino, &stat), Generation(0));
            }
            Err(e) => reply.error(e),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        let Some(rel) = self.path_for(ino) else {
            reply.error(Errno::ENOENT);
            return;
        };
        match self.stat(&rel, false) {
            Ok(stat) => reply.attr(&TTL, &self.attr(ino, &stat)),
            Err(e) => reply.error(e),
        }
    }

    fn setattr(
        &self,
        _req: &Request,
        ino: INodeNo,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        _fh: Option<FileHandle>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<fuser::BsdFileFlags>,
        _kill_suid_gid: bool,
        reply: ReplyAttr,
    ) {
        let Some(rel) = self.path_for(ino) else {
            reply.error(Errno::ENOENT);
            return;
        };
        if let Some(size) = size
            && let Err(e) = self.mutate(5, &rel, "", size, 0)
        {
            reply.error(e);
            return;
        }
        if let Some(mtime) = mtime {
            let ms = match mtime {
                TimeOrNow::SpecificTime(t) => t
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0),
                TimeOrNow::Now => phonebridge_core::pairing::now_unix_ms() as i64,
            };
            if let Err(e) = self.mutate(7, &rel, "", 0, ms) {
                reply.error(e);
                return;
            }
        }
        match self.stat(&rel, true) {
            Ok(stat) => reply.attr(&TTL, &self.attr(ino, &stat)),
            Err(e) => reply.error(e),
        }
    }

    fn mkdir(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        _owner: fuser::Owner,
        reply: ReplyEntry,
    ) {
        let Some(parent_path) = self.path_for(parent) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let Some(rel) = Self::join_rel(&parent_path, name) else {
            reply.error(Errno::EINVAL);
            return;
        };
        match self.mutate(1, &rel, "", 0, 0) {
            Ok(()) => match self.stat(&rel, true) {
                Ok(stat) => {
                    let ino = INodeNo(self.inode_for(&rel));
                    reply.entry(&TTL, &self.attr(ino, &stat), Generation(0));
                }
                Err(e) => reply.error(e),
            },
            Err(e) => reply.error(e),
        }
    }

    fn unlink(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let Some(parent_path) = self.path_for(parent) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let Some(rel) = Self::join_rel(&parent_path, name) else {
            reply.error(Errno::EINVAL);
            return;
        };
        match self.mutate(2, &rel, "", 0, 0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn rmdir(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEmpty) {
        let Some(parent_path) = self.path_for(parent) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let Some(rel) = Self::join_rel(&parent_path, name) else {
            reply.error(Errno::EINVAL);
            return;
        };
        match self.mutate(4, &rel, "", 0, 0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn rename(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        newparent: INodeNo,
        newname: &OsStr,
        flags: fuser::RenameFlags,
        _owner: Option<fuser::Owner>,
        reply: ReplyEmpty,
    ) {
        let (Some(parent_path), Some(newparent_path)) =
            (self.path_for(parent), self.path_for(newparent))
        else {
            reply.error(Errno::ENOENT);
            return;
        };
        let (Some(rel), Some(target)) = (
            Self::join_rel(&parent_path, name),
            Self::join_rel(&newparent_path, newname),
        ) else {
            reply.error(Errno::EINVAL);
            return;
        };
        if flags.contains(fuser::RenameFlags::RENAME_NOREPLACE) && self.stat(&target, false).is_ok()
        {
            reply.error(Errno::EEXIST);
            return;
        }
        match self.mutate(3, &rel, &target, 0, 0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn open(
        &self,
        _req: &Request,
        ino: INodeNo,
        flags: OpenFlags,
        _kill_suid_gid: bool,
        reply: ReplyOpen,
    ) {
        let Some(rel) = self.path_for(ino) else {
            reply.error(Errno::ENOENT);
            return;
        };
        // O_TRUNC = 0o1000 on Linux.
        if flags.0 & 0o1000 != 0
            && let Err(e) = self.mutate(5, &rel, "", 0, 0)
        {
            reply.error(e);
            return;
        }
        let fh = self.alloc_fh(&rel);
        reply.opened(fh, FopenFlags::empty());
    }

    fn read(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let Some(rel) = self.handles.lock().unwrap().get(&u64::from(fh)).cloned() else {
            reply.error(Errno::EBADF);
            return;
        };
        let state = self.state.clone();
        let peer = self.peer_id;
        // The phone caps each read reply (256 KiB), but FUSE treats a short reply as
        // end-of-file, so keep requesting until `size` bytes arrive or the phone hits EOF.
        let resp: Result<Vec<u8>, Errno> = self.rt.block_on(async move {
            let want = size as usize;
            let mut out = Vec::with_capacity(want);
            while out.len() < want {
                let r = state
                    .fs_request(
                        peer,
                        Body::FsReadRequest(FsReadRequest {
                            path: rel.clone(),
                            offset: offset + out.len() as u64,
                            length: (want - out.len()) as u64,
                        }),
                        OP_TIMEOUT,
                    )
                    .await;
                match r {
                    Ok(FsResponse::Read(r)) if r.error.is_empty() => {
                        let got = r.data.len();
                        out.extend_from_slice(&r.data);
                        if got == 0 || r.eof {
                            break;
                        }
                    }
                    Ok(FsResponse::Read(r)) => return Err(Self::errno_for(&r.error)),
                    _ => return Err(Errno::EIO),
                }
            }
            Ok(out)
        });
        match resp {
            Ok(data) => reply.data(&data),
            Err(e) => reply.error(e),
        }
    }

    fn write(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        data: &[u8],
        _write_flags: WriteFlags,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        reply: ReplyWrite,
    ) {
        let Some(rel) = self.handles.lock().unwrap().get(&u64::from(fh)).cloned() else {
            reply.error(Errno::EBADF);
            return;
        };
        // Phone caps each read at 256KiB; FUSE writes are <=128KiB typically.
        let state = self.state.clone();
        let peer = self.peer_id;
        let payload = data.to_vec();
        let resp = self.rt.block_on(async move {
            state
                .fs_request(
                    peer,
                    Body::FsWriteRequest(FsWriteRequest {
                        path: rel,
                        offset,
                        data: payload,
                    }),
                    OP_TIMEOUT,
                )
                .await
        });
        match resp {
            Ok(FsResponse::Write(r)) if r.ok => reply.written(data.len() as u32),
            Ok(FsResponse::Write(r)) => reply.error(Self::errno_for(&r.error)),
            _ => reply.error(Errno::EIO),
        }
    }

    fn flush(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _lock_owner: LockOwner,
        reply: ReplyEmpty,
    ) {
        let Some(rel) = self.handles.lock().unwrap().get(&u64::from(fh)).cloned() else {
            reply.ok();
            return;
        };
        match self.mutate(8, &rel, "", 0, 0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn release(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        _lock_owner: Option<LockOwner>,
        _flush: bool,
        reply: ReplyEmpty,
    ) {
        self.handles.lock().unwrap().remove(&u64::from(fh));
        reply.ok();
    }

    fn fsync(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _datasync: bool,
        reply: ReplyEmpty,
    ) {
        let Some(rel) = self.handles.lock().unwrap().get(&u64::from(fh)).cloned() else {
            reply.ok();
            return;
        };
        match self.mutate(8, &rel, "", 0, 0) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn opendir(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let Some(rel) = self.path_for(ino) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let fh = self.alloc_fh(&rel);
        reply.opened(fh, FopenFlags::empty());
    }

    fn readdir(
        &self,
        _req: &Request,
        ino: INodeNo,
        fh: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let Some(rel) = self
            .handles
            .lock()
            .unwrap()
            .get(&u64::from(fh))
            .cloned()
            .or_else(|| self.path_for(ino))
        else {
            reply.error(Errno::ENOENT);
            return;
        };
        let state = self.state.clone();
        let peer = self.peer_id;
        let rel_q = rel.clone();
        let resp = self.rt.block_on(async move {
            state
                .fs_request(
                    peer,
                    Body::FsListRequest(FsListRequest { path: rel_q }),
                    OP_TIMEOUT,
                )
                .await
        });
        let entries = match resp {
            Ok(FsResponse::List(r)) if r.error.is_empty() => r.entries,
            Ok(FsResponse::List(r)) => {
                reply.error(Self::errno_for(&r.error));
                return;
            }
            _ => {
                reply.error(Errno::EIO);
                return;
            }
        };
        let parent_rel = rel
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        let parent_ino = if rel.is_empty() {
            INodeNo(1)
        } else {
            INodeNo(self.inode_for(&parent_rel))
        };
        let mut all: Vec<(u64, FileType, String)> = vec![
            (u64::from(ino), FileType::Directory, ".".to_string()),
            (u64::from(parent_ino), FileType::Directory, "..".to_string()),
        ];
        for e in &entries {
            let child_rel = if rel.is_empty() {
                e.name.clone()
            } else {
                format!("{rel}/{}", e.name)
            };
            all.push((
                self.inode_for(&child_rel),
                if e.is_dir {
                    FileType::Directory
                } else {
                    FileType::RegularFile
                },
                e.name.clone(),
            ));
        }
        for (i, (child_ino, kind, name)) in all.into_iter().enumerate().skip(offset as usize) {
            if reply.add(INodeNo(child_ino), (i + 1) as u64, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn releasedir(
        &self,
        _req: &Request,
        _ino: INodeNo,
        fh: FileHandle,
        _flags: OpenFlags,
        reply: ReplyEmpty,
    ) {
        self.handles.lock().unwrap().remove(&u64::from(fh));
        reply.ok();
    }

    fn access(&self, _req: &Request, _ino: INodeNo, _mask: fuser::AccessFlags, reply: ReplyEmpty) {
        reply.ok();
    }

    fn create(
        &self,
        _req: &Request,
        parent: INodeNo,
        name: &OsStr,
        _mode: u32,
        _umask: u32,
        flags: i32,
        _kill_suid_gid: bool,
        _owner: fuser::Owner,
        reply: ReplyCreate,
    ) {
        let Some(parent_path) = self.path_for(parent) else {
            reply.error(Errno::ENOENT);
            return;
        };
        let Some(rel) = Self::join_rel(&parent_path, name) else {
            reply.error(Errno::EINVAL);
            return;
        };
        if let Err(e) = self.mutate(6, &rel, "", 0, 0) {
            reply.error(e);
            return;
        }
        if flags & 0o1000 != 0
            && let Err(e) = self.mutate(5, &rel, "", 0, 0)
        {
            reply.error(e);
            return;
        }
        match self.stat(&rel, true) {
            Ok(stat) => {
                let ino = INodeNo(self.inode_for(&rel));
                let fh = self.alloc_fh(&rel);
                reply.created(
                    &TTL,
                    &self.attr(ino, &stat),
                    Generation(0),
                    fh,
                    FopenFlags::empty(),
                );
            }
            Err(e) => reply.error(e),
        }
    }
}
