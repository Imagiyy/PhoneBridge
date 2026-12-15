//! Folder sync engine (Phase 6).
//!
//! Two-way sync between a local folder and a remote (phone) folder using
//! per-file version vectors, tombstones for deletes, conflict copies for
//! concurrent edits, rename detection by content hash, and a trash folder
//! instead of hard deletes. Transport-agnostic: callers exchange
//! [`FileRecord`] manifests, then execute the [`Action`]s from
//! [`reconcile`] (transfers on the daemon, plain copies in tests).

pub mod db;

use std::collections::{BTreeMap, HashMap};

pub use db::{SyncDb, join_rel, scan_dir, scan_dir_with_cache};

/// Stable per-device identifier used as version-vector keys.
pub type DeviceId = String;

/// Per-file version vector: device id -> that device's edit counter for the file.
pub type VersionVector = BTreeMap<DeviceId, u64>;

/// One observed file at scan time (no sync metadata).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEntry {
    /// Path relative to the sync root, `/`-separated.
    pub rel_path: String,
    pub size: u64,
    pub mtime_ms: i64,
    /// BLAKE3 of the file contents, hex-encoded.
    pub blake3: String,
}

/// Synced knowledge about one path on one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    pub rel_path: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub blake3: String,
    pub vector: VersionVector,
    pub tombstone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Local version wins; copy local -> remote (remote old version goes to trash).
    Push { path: String },
    /// Remote version wins; copy remote -> local.
    Pull { path: String },
    /// Local tombstone dominates: move remote file to remote trash.
    DeleteRemote { path: String },
    /// Remote tombstone dominates: move local file to local trash.
    DeleteLocal { path: String },
    /// Rename detected (same content hash): rename on remote.
    RenameRemote { from: String, to: String },
    /// Rename detected: rename on local.
    RenameLocal { from: String, to: String },
    /// Concurrent edits: `winner` content takes the path on both sides,
    /// loser content is preserved at `conflict_path` on both sides.
    Conflict {
        path: String,
        winner: Side,
        conflict_path: String,
    },
    /// Both sides already agree on content; only vectors need merging.
    RecordBoth { path: String },
}

/// Merges two version vectors (per-device max).
pub fn merge_vectors(a: &VersionVector, b: &VersionVector) -> VersionVector {
    let mut out = a.clone();
    for (dev, counter) in b {
        let entry = out.entry(dev.clone()).or_insert(0);
        *entry = (*entry).max(*counter);
    }
    out
}

/// True if `a` dominates `b` (every counter >= and at least one >).
pub fn dominates(a: &VersionVector, b: &VersionVector) -> bool {
    let mut strict = false;
    for (dev, counter_a) in a {
        let counter_b = b.get(dev).copied().unwrap_or(0);
        if counter_a < &counter_b {
            return false;
        }
        if counter_a > &counter_b {
            strict = true;
        }
    }
    for dev in b.keys() {
        if !a.contains_key(dev) {
            return false;
        }
    }
    strict
}

/// True if the vectors are concurrent (neither dominates, not equal).
pub fn concurrent(a: &VersionVector, b: &VersionVector) -> bool {
    a != b && !dominates(a, b) && !dominates(b, a)
}

/// Deterministic conflict-copy path for `path` holding `loser_device`'s version.
pub fn conflict_path(path: &str, loser_device: &str, loser_vector: &VersionVector) -> String {
    let short: String = loser_device.chars().take(8).collect();
    let sum: u64 = loser_vector.values().sum();
    let (stem, ext) = match path.rfind('.') {
        Some(i)
            if i > 0 && !path[..i].contains('/')
                || (i > 0 && path[..i].rsplit('/').next().is_some_and(|s| !s.is_empty())) =>
        {
            (&path[..i], Some(&path[i + 1..]))
        }
        _ => (path, None),
    };
    match ext {
        Some(ext) if !ext.is_empty() && !ext.contains('/') => {
            format!("{stem} (conflicted-{short}-{sum}).{ext}")
        }
        _ => format!("{stem} (conflicted-{short}-{sum})"),
    }
}

/// Pure reconciliation of post-observe records from both sides.
pub fn reconcile(
    local: &HashMap<String, FileRecord>,
    remote: &HashMap<String, FileRecord>,
    local_device: &str,
    remote_device: &str,
) -> Vec<Action> {
    let mut actions = Vec::new();

    // Rename detection pre-pass: a path tombstoned on one side whose hash now
    // lives at a new path on the same side, unchanged on the other side.
    let mut renamed_from_local: Vec<String> = Vec::new();
    let mut renamed_from_remote: Vec<String> = Vec::new();
    detect_renames(
        local,
        remote,
        Side::Local,
        &mut renamed_from_local,
        &mut actions,
    );
    detect_renames(
        remote,
        local,
        Side::Remote,
        &mut renamed_from_remote,
        &mut actions,
    );
    let skip: std::collections::HashSet<&str> = renamed_from_local
        .iter()
        .chain(renamed_from_remote.iter())
        .map(|s| s.as_str())
        .collect();

    let mut paths: std::collections::BTreeSet<&String> = local.keys().collect();
    paths.extend(remote.keys());
    for path in paths {
        if skip.contains(path.as_str()) {
            continue;
        }
        let l = local.get(path);
        let r = remote.get(path);
        match (l, r) {
            (Some(l), None) => {
                if !l.tombstone {
                    actions.push(Action::Push { path: path.clone() });
                }
                // Local-only tombstone: nothing remote to delete; the record
                // itself propagates on the next manifest exchange.
            }
            (None, Some(r)) => {
                if !r.tombstone {
                    actions.push(Action::Pull { path: path.clone() });
                }
            }
            (Some(l), Some(r)) => match (l.tombstone, r.tombstone) {
                (false, false) => {
                    if l.blake3 == r.blake3 {
                        actions.push(Action::RecordBoth { path: path.clone() });
                    } else if dominates(&l.vector, &r.vector) {
                        actions.push(Action::Push { path: path.clone() });
                    } else if dominates(&r.vector, &l.vector) {
                        actions.push(Action::Pull { path: path.clone() });
                    } else {
                        // Concurrent edits (or equal vectors with different
                        // content): newer mtime wins, hash breaks ties so both
                        // sides pick the same winner deterministically.
                        let local_wins = (l.mtime_ms, &l.blake3) >= (r.mtime_ms, &r.blake3);
                        let (winner, loser_device, loser_vector) = if local_wins {
                            (Side::Local, remote_device, &r.vector)
                        } else {
                            (Side::Remote, local_device, &l.vector)
                        };
                        actions.push(Action::Conflict {
                            path: path.clone(),
                            winner,
                            conflict_path: conflict_path(path, loser_device, loser_vector),
                        });
                    }
                }
                (true, false) => {
                    if dominates(&l.vector, &r.vector) {
                        actions.push(Action::DeleteRemote { path: path.clone() });
                    } else {
                        // Delete-vs-edit: the edit survives (resurrect).
                        actions.push(Action::Pull { path: path.clone() });
                    }
                }
                (false, true) => {
                    if dominates(&r.vector, &l.vector) {
                        actions.push(Action::DeleteLocal { path: path.clone() });
                    } else {
                        actions.push(Action::Push { path: path.clone() });
                    }
                }
                (true, true) => {
                    actions.push(Action::RecordBoth { path: path.clone() });
                }
            },
            (None, None) => unreachable!(),
        }
    }
    actions
}

/// Finds rename pairs on `side` (tombstoned `from`, new `to` with same hash,
/// `from` unchanged on the other side) and emits rename actions. Matched
/// `from` paths are collected into `handled` for the main loop to skip.
fn detect_renames(
    side: &HashMap<String, FileRecord>,
    other: &HashMap<String, FileRecord>,
    which: Side,
    handled: &mut Vec<String>,
    actions: &mut Vec<Action>,
) {
    // Index live side records by hash for added paths.
    for (to_path, to_rec) in side {
        if to_rec.tombstone {
            continue;
        }
        // `to` must be new on this side relative to the other side's knowledge:
        // absent (or tombstoned) on the other side.
        if let Some(o) = other.get(to_path)
            && !o.tombstone
        {
            continue;
        }
        // Find a tombstoned path on this side with the same hash, still live
        // and unchanged on the other side.
        let from_match = side.iter().find(|(from_path, from_rec)| {
            from_rec.tombstone
                && !handled.contains(*from_path)
                && from_rec.blake3 == to_rec.blake3
                && other
                    .get(*from_path)
                    .is_some_and(|o| !o.tombstone && o.blake3 == from_rec.blake3)
        });
        if let Some((from_path, _)) = from_match {
            match which {
                Side::Local => actions.push(Action::RenameRemote {
                    from: from_path.clone(),
                    to: to_path.clone(),
                }),
                Side::Remote => actions.push(Action::RenameLocal {
                    from: from_path.clone(),
                    to: to_path.clone(),
                }),
            }
            handled.push(from_path.clone());
            handled.push(to_path.clone());
        }
    }
}

/// Builds the record both sides store after a successful sync of `winner`:
/// winner content with the merged version vector.
pub fn synced_record(winner: &FileRecord, other: Option<&FileRecord>) -> FileRecord {
    let vector = match other {
        Some(o) => merge_vectors(&winner.vector, &o.vector),
        None => winner.vector.clone(),
    };
    FileRecord {
        rel_path: winner.rel_path.clone(),
        size: winner.size,
        mtime_ms: winner.mtime_ms,
        blake3: winner.blake3.clone(),
        vector,
        tombstone: false,
    }
}

/// Builds the tombstone record both sides store after a synced delete.
pub fn synced_tombstone(deleted: &FileRecord, other: Option<&FileRecord>) -> FileRecord {
    let vector = match other {
        Some(o) => merge_vectors(&deleted.vector, &o.vector),
        None => deleted.vector.clone(),
    };
    FileRecord {
        rel_path: deleted.rel_path.clone(),
        size: deleted.size,
        mtime_ms: deleted.mtime_ms,
        blake3: deleted.blake3.clone(),
        vector,
        tombstone: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str, hash: &str, mtime: i64, vec: &[(&str, u64)], tomb: bool) -> FileRecord {
        FileRecord {
            rel_path: path.to_string(),
            size: 10,
            mtime_ms: mtime,
            blake3: hash.to_string(),
            vector: vec.iter().map(|(d, c)| (d.to_string(), *c)).collect(),
            tombstone: tomb,
        }
    }

    fn map(recs: Vec<FileRecord>) -> HashMap<String, FileRecord> {
        recs.into_iter().map(|r| (r.rel_path.clone(), r)).collect()
    }

    #[test]
    fn vector_dominance_and_merge() {
        let a: VersionVector = [("pc".into(), 2), ("phone".into(), 1)]
            .into_iter()
            .collect();
        let b: VersionVector = [("pc".into(), 1), ("phone".into(), 1)]
            .into_iter()
            .collect();
        assert!(dominates(&a, &b));
        assert!(!dominates(&b, &a));
        assert!(!concurrent(&a, &b));
        let c: VersionVector = [("pc".into(), 1), ("phone".into(), 3)]
            .into_iter()
            .collect();
        assert!(concurrent(&a, &c));
        assert_eq!(merge_vectors(&a, &c)["phone"], 3);
        assert_eq!(merge_vectors(&a, &c)["pc"], 2);
    }

    #[test]
    fn conflict_path_naming() {
        let v: VersionVector = [("phone-device-x".into(), 4)].into_iter().collect();
        assert_eq!(
            conflict_path("dir/note.txt", "phone-device-x", &v),
            "dir/note (conflicted-phone-de-4).txt"
        );
        assert_eq!(
            conflict_path("README", "phone-device-x", &v),
            "README (conflicted-phone-de-4)"
        );
    }

    #[test]
    fn reconcile_basic_cases() {
        // New local file -> Push
        let l = map(vec![rec("a.txt", "h1", 100, &[("pc", 1)], false)]);
        assert_eq!(
            reconcile(&l, &map(vec![]), "pc", "phone"),
            vec![Action::Push {
                path: "a.txt".into()
            }]
        );
        // Remote edit dominates -> Pull
        let l = map(vec![rec("a.txt", "h1", 100, &[("pc", 1)], false)]);
        let r = map(vec![rec(
            "a.txt",
            "h2",
            200,
            &[("pc", 1), ("phone", 1)],
            false,
        )]);
        assert_eq!(
            reconcile(&l, &r, "pc", "phone"),
            vec![Action::Pull {
                path: "a.txt".into()
            }]
        );
        // Concurrent edits -> Conflict, newer wins
        let l = map(vec![rec("a.txt", "h1", 100, &[("pc", 2)], false)]);
        let r = map(vec![rec("a.txt", "h2", 200, &[("phone", 1)], false)]);
        let acts = reconcile(&l, &r, "pc", "phone");
        assert_eq!(acts.len(), 1);
        match &acts[0] {
            Action::Conflict { winner, .. } => assert_eq!(*winner, Side::Remote),
            other => panic!("expected conflict, got {other:?}"),
        }
        // Local tombstone dominates unchanged remote -> DeleteRemote
        let l = map(vec![rec("a.txt", "h1", 100, &[("pc", 2)], true)]);
        let r = map(vec![rec("a.txt", "h1", 100, &[("pc", 1)], false)]);
        assert_eq!(
            reconcile(&l, &r, "pc", "phone"),
            vec![Action::DeleteRemote {
                path: "a.txt".into()
            }]
        );
        // Delete-vs-edit -> resurrect via Pull
        let l = map(vec![rec("a.txt", "h1", 100, &[("pc", 2)], true)]);
        let r = map(vec![rec(
            "a.txt",
            "h2",
            200,
            &[("pc", 1), ("phone", 1)],
            false,
        )]);
        assert_eq!(
            reconcile(&l, &r, "pc", "phone"),
            vec![Action::Pull {
                path: "a.txt".into()
            }]
        );
    }
}
