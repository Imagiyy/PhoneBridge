//! Shared resumable, BLAKE3-verified chunked file transfer helpers.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    Link, PROTOCOL_VERSION,
    proto::{Body, Envelope, FileAccept, FileChunk, FileDone, FileOffer},
    sanitize::{sanitize_filename, sanitize_rel_path, unique_dest_path},
};

/// Chunk size for file streaming (64 KiB keeps control envelopes responsive).
pub const FILE_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferStatus {
    pub transfer_id: String,
    pub direction: String,
    pub file_name: String,
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub state: String,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PartMeta {
    transfer_id: String,
    file_name: String,
    total_bytes: u64,
    expected_blake3: String,
    #[serde(default)]
    rel_path: String,
}

/// Computes the 32-byte BLAKE3 hash of a local file.
pub fn compute_blake3_file(path: &Path) -> Result<([u8; 32], u64)> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let total = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; FILE_CHUNK_BYTES];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok((*hasher.finalize().as_bytes(), total))
}

/// [`compute_blake3_file`] on Tokio's blocking pool, so hashing a large file
/// does not stall the async runtime.
pub async fn compute_blake3_file_async(path: PathBuf) -> Result<([u8; 32], u64)> {
    tokio::task::spawn_blocking(move || compute_blake3_file(&path))
        .await
        .map_err(|e| anyhow::anyhow!("hashing task failed: {e}"))?
}

/// Manages an incoming resumable file transfer backed by `.part` + `.meta.json`.
pub struct IncomingFileReceiver {
    dest_dir: PathBuf,
    /// Subdirectory of `dest_dir` for relative-path (sync) transfers.
    dest_subdir: PathBuf,
    /// True when the offer carried an exact `rel_path` (overwrite in place).
    exact: bool,
    part_path: PathBuf,
    meta_path: PathBuf,
    file: File,
    safe_name: String,
    total_bytes: u64,
    expected_hash: [u8; 32],
    received_bytes: u64,
}

impl IncomingFileReceiver {
    /// Prepares or resumes an incoming transfer inside `dest_dir/.partial/`.
    pub fn prepare(dest_dir: &Path, offer: &FileOffer) -> Result<(Self, u64)> {
        let expected_hash: [u8; 32] = offer
            .blake3_hash
            .clone()
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid blake3 hash length"))?;
        let mut safe_name = sanitize_filename(&offer.file_name).map_err(anyhow::Error::msg)?;

        fs::create_dir_all(dest_dir)?;
        let partial_dir = dest_dir.join(".partial");
        fs::create_dir_all(&partial_dir)?;

        let expected_hex = hex::encode(expected_hash);
        // Relative-path (sync) transfers land at an exact nested destination;
        // legacy offers keep the flat, non-clobbering behaviour.
        let (dest_subdir, exact, resume_key) = if offer.rel_path.is_empty() {
            (
                dest_dir.to_path_buf(),
                false,
                format!("{expected_hex}_{safe_name}"),
            )
        } else {
            let rel = sanitize_rel_path(&offer.rel_path).map_err(anyhow::Error::msg)?;
            // The exact destination name comes from `rel_path` (which keeps dotfiles
            // like `.nomedia`), not from the display `file_name`.
            if let Some(name) = rel.file_name().and_then(|n| n.to_str()) {
                safe_name = name.to_string();
            }
            let parent = rel.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            let subdir = if parent.as_os_str().is_empty() {
                dest_dir.to_path_buf()
            } else {
                dest_dir.join(parent)
            };
            let rel_digest = hex::encode(blake3::hash(offer.rel_path.as_bytes()).as_bytes()[..8].to_vec());
            (
                subdir,
                true,
                format!("{}_rel{rel_digest}", &expected_hex[..16]),
            )
        };
        // Resume key uses the expected BLAKE3 hash (+ rel path) so re-sent interrupted files resume even with a new transfer_id.
        let key = resume_key;
        let part_path = partial_dir.join(format!("{key}.part"));
        let meta_path = partial_dir.join(format!("{key}.meta.json"));

        let mut resume_offset = 0u64;
        if part_path.exists() && meta_path.exists() {
            if let Ok(raw_meta) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<PartMeta>(&raw_meta) {
                    let len = fs::metadata(&part_path)?.len();
                    if meta.expected_blake3 == expected_hex
                        && meta.total_bytes == offer.total_bytes
                        && meta.rel_path == offer.rel_path
                        && len <= offer.total_bytes
                    {
                        resume_offset = len;
                    }
                }
            }
        }

        if resume_offset == 0 {
            let meta = PartMeta {
                transfer_id: offer.transfer_id.clone(),
                file_name: safe_name.clone(),
                total_bytes: offer.total_bytes,
                expected_blake3: expected_hex,
                rel_path: offer.rel_path.clone(),
            };
            fs::write(&meta_path, serde_json::to_vec(&meta)?)?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&part_path)?;
        if resume_offset == 0 {
            file.set_len(0)?;
        }
        file.seek(SeekFrom::Start(resume_offset))?;

        Ok((
            Self {
                dest_dir: dest_dir.to_path_buf(),
                dest_subdir,
                exact,
                part_path,
                meta_path,
                file,
                safe_name,
                total_bytes: offer.total_bytes,
                expected_hash,
                received_bytes: resume_offset,
            },
            resume_offset,
        ))
    }

    pub fn received_bytes(&self) -> u64 {
        self.received_bytes
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn file_name(&self) -> &str {
        &self.safe_name
    }

    /// Appends a verified chunk at the expected offset.
    pub fn write_chunk(&mut self, offset: u64, data: &[u8]) -> Result<u64> {
        if offset != self.received_bytes {
            bail!(
                "unexpected chunk offset {offset} (expected {})",
                self.received_bytes
            );
        }
        let next = self
            .received_bytes
            .checked_add(data.len() as u64)
            .ok_or_else(|| anyhow::anyhow!("transfer byte overflow"))?;
        if next > self.total_bytes {
            bail!("chunk exceeds declared total_bytes");
        }
        self.file.write_all(data)?;
        self.received_bytes = next;
        Ok(self.received_bytes)
    }

    /// [`Self::finalize`] on Tokio's blocking pool (it re-hashes the whole file).
    pub async fn finalize_async(self) -> Result<(PathBuf, [u8; 32])> {
        tokio::task::spawn_blocking(move || self.finalize())
            .await
            .map_err(|e| anyhow::anyhow!("finalize task failed: {e}"))?
    }

    /// Verifies the full `.part` file BLAKE3 hash and atomically moves it into `dest_dir`.
    pub fn finalize(mut self) -> Result<(PathBuf, [u8; 32])> {
        self.file.flush()?;
        if self.received_bytes != self.total_bytes {
            bail!(
                "incomplete file: got {} of {} bytes",
                self.received_bytes,
                self.total_bytes
            );
        }
        let (actual_hash, actual_len) = compute_blake3_file(&self.part_path)?;
        if actual_len != self.total_bytes || actual_hash != self.expected_hash {
            let _ = fs::remove_file(&self.part_path);
            let _ = fs::remove_file(&self.meta_path);
            bail!("BLAKE3 verification failed");
        }

        let final_path = if self.exact {
            fs::create_dir_all(&self.dest_subdir)?;
            let p = self.dest_subdir.join(&self.safe_name);
            if p.is_dir() {
                bail!("destination is a directory: {}", p.display());
            }
            p
        } else {
            unique_dest_path(&self.dest_dir, &self.safe_name)
        };
        fs::rename(&self.part_path, &final_path)?;
        let _ = fs::remove_file(&self.meta_path);
        Ok((final_path, actual_hash))
    }
}

/// Streams a local file from `offset` over a [`Link`] in 64 KiB chunks.
pub async fn stream_file_chunks<F>(
    link: &dyn Link,
    transfer_id: &str,
    path: &Path,
    start_offset: u64,
    next_msg_id: &std::sync::atomic::AtomicU64,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(u64),
{
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start_offset))?;
    let mut offset = start_offset;
    let mut buf = vec![0u8; FILE_CHUNK_BYTES];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let id = next_msg_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id,
            reply_to: 0,
            body: Some(Body::FileChunk(FileChunk {
                transfer_id: transfer_id.to_string(),
                offset,
                data: buf[..n].to_vec(),
            })),
        };
        link.send_envelope(&env).await?;
        offset += n as u64;
        on_progress(offset);
    }
    Ok(())
}

/// Builds a [`FileOffer`] envelope for `path`.
pub fn build_file_offer(transfer_id: String, path: &Path, msg_id: u64) -> Result<(Envelope, [u8; 32], u64, String)> {
    build_file_offer_rel(transfer_id, path, "", msg_id)
}

/// Builds a [`FileOffer`] envelope carrying an exact destination `rel_path`
/// (relative to the receiver's transfer root) for sync transfers.
pub fn build_file_offer_rel(
    transfer_id: String,
    path: &Path,
    rel_path: &str,
    msg_id: u64,
) -> Result<(Envelope, [u8; 32], u64, String)> {
    if !rel_path.is_empty() {
        sanitize_rel_path(rel_path).map_err(anyhow::Error::msg)?;
    }
    let raw_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("missing file name"))?;
    let safe_name = sanitize_filename(raw_name).map_err(anyhow::Error::msg)?;
    let (hash, total_bytes) = compute_blake3_file(path)?;
    let env = Envelope {
        version: PROTOCOL_VERSION,
        id: msg_id,
        reply_to: 0,
        body: Some(Body::FileOffer(FileOffer {
            transfer_id,
            file_name: safe_name.clone(),
            total_bytes,
            blake3_hash: hash.to_vec(),
            rel_path: rel_path.to_string(),
        })),
    };
    Ok((env, hash, total_bytes, safe_name))
}

/// [`build_file_offer_rel`] on Tokio's blocking pool (it hashes the whole file).
pub async fn build_file_offer_rel_async(
    transfer_id: String,
    path: PathBuf,
    rel_path: String,
    msg_id: u64,
) -> Result<(Envelope, [u8; 32], u64, String)> {
    tokio::task::spawn_blocking(move || build_file_offer_rel(transfer_id, &path, &rel_path, msg_id))
        .await
        .map_err(|e| anyhow::anyhow!("hashing task failed: {e}"))?
}

/// Helper to construct a [`FileAccept`] envelope.
pub fn build_file_accept(
    msg_id: u64,
    reply_to: u64,
    transfer_id: String,
    accepted: bool,
    resume_offset: u64,
    reason: String,
) -> Envelope {
    Envelope {
        version: PROTOCOL_VERSION,
        id: msg_id,
        reply_to,
        body: Some(Body::FileAccept(FileAccept {
            transfer_id,
            accepted,
            resume_offset,
            reason,
        })),
    }
}

/// Helper to construct a [`FileDone`] envelope.
pub fn build_file_done(
    msg_id: u64,
    transfer_id: String,
    ok: bool,
    hash: &[u8; 32],
    reason: String,
) -> Envelope {
    Envelope {
        version: PROTOCOL_VERSION,
        id: msg_id,
        reply_to: 0,
        body: Some(Body::FileDone(FileDone {
            transfer_id,
            ok,
            blake3_hash: hash.to_vec(),
            reason,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_partial_transfer_and_verifies_blake3() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let src_file = src_dir.path().join("sample.bin");
        let payload: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
        fs::write(&src_file, &payload).unwrap();

        let (hash, total) = compute_blake3_file(&src_file).unwrap();
        let offer1 = FileOffer {
            transfer_id: "t1".into(),
            file_name: "../sample.bin".into(),
            total_bytes: total,
            blake3_hash: hash.to_vec(),
            rel_path: String::new(),
        };
        let (mut rx1, off1) = IncomingFileReceiver::prepare(dst_dir.path(), &offer1).unwrap();
        assert_eq!(off1, 0);
        rx1.write_chunk(0, &payload[..65_536]).unwrap();
        drop(rx1); // Simulate disconnect mid-transfer

        let offer2 = FileOffer {
            transfer_id: "t2".into(),
            file_name: "sample.bin".into(),
            total_bytes: total,
            blake3_hash: hash.to_vec(),
            rel_path: String::new(),
        };
        let (mut rx2, off2) = IncomingFileReceiver::prepare(dst_dir.path(), &offer2).unwrap();
        assert_eq!(off2, 65_536);
        rx2.write_chunk(65_536, &payload[65_536..]).unwrap();
        let (saved, verified) = rx2.finalize().unwrap();
        assert_eq!(verified, hash);
        assert_eq!(fs::read(saved).unwrap(), payload);
    }

    #[test]
    fn rel_path_transfer_lands_at_exact_nested_path_and_overwrites() {
        let dst_dir = tempfile::tempdir().unwrap();
        let payload = b"hello sync".to_vec();
        let hash = blake3::hash(&payload);
        let offer = FileOffer {
            transfer_id: "t9".into(),
            file_name: "note.txt".into(),
            total_bytes: payload.len() as u64,
            blake3_hash: hash.as_bytes().to_vec(),
            rel_path: "sub/dir/note.txt".into(),
        };
        let (mut rx, off) = IncomingFileReceiver::prepare(dst_dir.path(), &offer).unwrap();
        assert_eq!(off, 0);
        rx.write_chunk(0, &payload).unwrap();
        let (saved, _) = rx.finalize().unwrap();
        assert_eq!(saved, dst_dir.path().join("sub/dir/note.txt"));
        assert_eq!(fs::read(&saved).unwrap(), payload);

        // Second transfer to the same exact path overwrites in place.
        let payload2 = b"v2".to_vec();
        let hash2 = blake3::hash(&payload2);
        let offer2 = FileOffer {
            transfer_id: "t10".into(),
            file_name: "note.txt".into(),
            total_bytes: payload2.len() as u64,
            blake3_hash: hash2.as_bytes().to_vec(),
            rel_path: "sub/dir/note.txt".into(),
        };
        let (mut rx2, _) = IncomingFileReceiver::prepare(dst_dir.path(), &offer2).unwrap();
        rx2.write_chunk(0, &payload2).unwrap();
        let (saved2, _) = rx2.finalize().unwrap();
        assert_eq!(saved2, saved);
        assert_eq!(fs::read(&saved2).unwrap(), payload2);
    }

    #[tokio::test]
    async fn async_offer_and_finalize_match_blocking_versions() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();
        let src = src_dir.path().join("a.bin");
        let payload: Vec<u8> = (0..200_000).map(|i| (i % 253) as u8).collect();
        fs::write(&src, &payload).unwrap();

        let (env, hash, total, name) =
            build_file_offer_rel_async("t20".into(), src.clone(), String::new(), 1)
                .await
                .unwrap();
        assert_eq!((hash, total), compute_blake3_file(&src).unwrap());
        assert_eq!(compute_blake3_file_async(src.clone()).await.unwrap(), (hash, total));
        let Some(Body::FileOffer(offer)) = env.body else { panic!("expected FileOffer") };
        assert_eq!(name, "a.bin");

        let (mut rx, _) = IncomingFileReceiver::prepare(dst_dir.path(), &offer).unwrap();
        rx.write_chunk(0, &payload).unwrap();
        let (saved, verified) = rx.finalize_async().await.unwrap();
        assert_eq!(verified, hash);
        assert_eq!(fs::read(saved).unwrap(), payload);
    }

    #[test]
    fn rel_path_transfer_keeps_dotfile_name() {
        let dst_dir = tempfile::tempdir().unwrap();
        let payload = b"".to_vec();
        let hash = blake3::hash(&payload);
        let offer = FileOffer {
            transfer_id: "t11".into(),
            file_name: "nomedia".into(),
            total_bytes: 0,
            blake3_hash: hash.as_bytes().to_vec(),
            rel_path: "Pictures/.nomedia".into(),
        };
        let (rx, _) = IncomingFileReceiver::prepare(dst_dir.path(), &offer).unwrap();
        let (saved, _) = rx.finalize().unwrap();
        assert_eq!(saved, dst_dir.path().join("Pictures/.nomedia"));
    }
}

