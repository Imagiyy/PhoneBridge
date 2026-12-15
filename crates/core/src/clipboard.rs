//! Bidirectional clipboard loop-prevention, hash caching, and MIME/size validation.
//!
//! Security & privacy: clipboard contents are NEVER logged or written to diagnostics.

use std::collections::{HashMap, VecDeque};

use crate::proto::ClipboardUpdate;

/// Maximum single clipboard payload sent over the encrypted link (8 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;

/// Maximum recent content hashes kept for echo suppression.
const HASH_CACHE_CAP: usize = 32;

/// Validates and normalizes supported clipboard MIME types (`text/plain` or common image formats).
pub fn normalize_clipboard_mime(raw: &str) -> Option<&'static str> {
    let base = raw.split(';').next().unwrap_or("").trim();
    if base.eq_ignore_ascii_case("text/plain")
        || base.eq_ignore_ascii_case("text/plain;charset=utf-8")
        || base.eq_ignore_ascii_case("UTF8_STRING")
        || base.eq_ignore_ascii_case("STRING")
    {
        return Some("text/plain");
    }
    if base.eq_ignore_ascii_case("image/png") {
        return Some("image/png");
    }
    if base.eq_ignore_ascii_case("image/jpeg") || base.eq_ignore_ascii_case("image/jpg") {
        return Some("image/jpeg");
    }
    if base.eq_ignore_ascii_case("image/webp") {
        return Some("image/webp");
    }
    None
}

/// Echo-loop guard tracking `origin_id`, monotonic `seq` numbers, and a bounded BLAKE3 cache.
#[derive(Debug)]
pub struct ClipboardGuard {
    local_origin: String,
    next_seq: u64,
    remote_seq: HashMap<String, u64>,
    last_local_hash: Option<[u8; 32]>,
    suppressed_echoes: VecDeque<[u8; 32]>,
}

impl ClipboardGuard {
    pub fn new(local_origin: String) -> Self {
        Self {
            local_origin,
            next_seq: 0,
            remote_seq: HashMap::new(),
            last_local_hash: None,
            suppressed_echoes: VecDeque::with_capacity(HASH_CACHE_CAP),
        }
    }

    pub fn local_origin(&self) -> &str {
        &self.local_origin
    }

    /// Validates an observed local clipboard change and produces a wire `ClipboardUpdate`.
    /// Returns `None` if sensitive, unsupported, oversized, unchanged, or caused by a remote echo.
    pub fn prepare_outgoing(
        &mut self,
        raw_mime: &str,
        data: &[u8],
        sensitive: bool,
    ) -> Option<ClipboardUpdate> {
        if sensitive || data.is_empty() || data.len() > MAX_CLIPBOARD_BYTES {
            return None;
        }
        let mime = normalize_clipboard_mime(raw_mime)?;
        let hash = *blake3::hash(data).as_bytes();

        if self.suppressed_echoes.iter().any(|h| h == &hash) {
            self.last_local_hash = Some(hash);
            return None;
        }
        if self.last_local_hash == Some(hash) {
            return None;
        }

        self.last_local_hash = Some(hash);
        self.next_seq = self.next_seq.saturating_add(1);
        Some(ClipboardUpdate {
            origin_id: self.local_origin.clone(),
            seq: self.next_seq,
            mime_type: mime.to_string(),
            data: data.to_vec(),
            blake3_hash: hash.to_vec(),
            sensitive: false,
        })
    }

    /// Validates an incoming remote `ClipboardUpdate` and records its hash to prevent echo loops
    /// when applying it to the local clipboard.
    pub fn accept_incoming<'a>(
        &mut self,
        update: &'a ClipboardUpdate,
    ) -> Option<(&'static str, &'a [u8])> {
        if update.sensitive
            || update.origin_id.is_empty()
            || update.origin_id == self.local_origin
            || update.data.is_empty()
            || update.data.len() > MAX_CLIPBOARD_BYTES
            || update.seq == 0
        {
            return None;
        }

        let prev = self.remote_seq.get(&update.origin_id).copied().unwrap_or(0);
        if update.seq <= prev {
            return None;
        }

        let mime = normalize_clipboard_mime(&update.mime_type)?;
        let computed = *blake3::hash(&update.data).as_bytes();
        if !update.blake3_hash.is_empty() && update.blake3_hash.as_slice() != computed.as_slice() {
            return None;
        }

        self.remote_seq.insert(update.origin_id.clone(), update.seq);
        self.last_local_hash = Some(computed);
        if !self.suppressed_echoes.iter().any(|h| h == &computed) {
            if self.suppressed_echoes.len() >= HASH_CACHE_CAP {
                self.suppressed_echoes.pop_front();
            }
            self.suppressed_echoes.push_back(computed);
        }

        Some((mime, &update.data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_sensitive_and_oversized_clips() {
        let mut guard = ClipboardGuard::new("linux-1".into());
        assert!(
            guard
                .prepare_outgoing("text/plain", b"s3cr3t-otp", true)
                .is_none()
        );
        assert!(guard.prepare_outgoing("text/plain", b"", false).is_none());
        let big = vec![b'a'; MAX_CLIPBOARD_BYTES + 1];
        assert!(guard.prepare_outgoing("text/plain", &big, false).is_none());
    }

    #[test]
    fn rapid_hundred_copies_produce_zero_echo_loops() {
        let mut linux = ClipboardGuard::new("linux-a".into());
        let mut android = ClipboardGuard::new("android-b".into());

        for i in 1..=100u32 {
            let text = format!("clipboard-item-{i}");
            let msg = linux
                .prepare_outgoing("text/plain", text.as_bytes(), false)
                .expect("fresh local copy should emit");

            // Android receives it, sets system clipboard, and OS fires a local clipboard listener echo:
            let (mime, payload) = android
                .accept_incoming(&msg)
                .expect("remote peer should accept");
            assert_eq!(mime, "text/plain");
            assert_eq!(payload, text.as_bytes());
            assert!(
                android
                    .prepare_outgoing("text/plain", payload, false)
                    .is_none(),
                "echo back after remote write must be suppressed on iteration {i}"
            );

            // Duplicate seq replay must be ignored:
            assert!(android.accept_incoming(&msg).is_none());
        }

        // Now reverse direction rapidly 100 times (phone -> linux)
        for i in 101..=200u32 {
            let png_like = format!("PNGDATA-{i}").into_bytes();
            let msg = android
                .prepare_outgoing("image/png", &png_like, false)
                .expect("phone copy should emit");

            let (mime, payload) = linux.accept_incoming(&msg).expect("linux should accept");
            assert_eq!(mime, "image/png");
            assert!(linux.prepare_outgoing(mime, payload, false).is_none());
        }
    }
}
