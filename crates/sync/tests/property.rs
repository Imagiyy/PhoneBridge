//! Property tests for the folder sync engine: random edit/delete/rename/
//! disconnect sequences on both replicas must converge with no data loss.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use phonebridge_sync::{
    Action, FileRecord, Side, SyncDb, join_rel, reconcile, scan_dir, synced_record,
    synced_tombstone,
};
use proptest::prelude::*;

const PATHS: [&str; 3] = ["a.txt", "sub/b.txt", "c.bin"];
const CONTENTS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];
const DEV_A: &str = "device-a";
const DEV_B: &str = "device-b";
const TRASH: &str = ".phonebridge-trash";

fn hash_of(bytes: &[u8]) -> String {
    hex::encode(blake3::hash(bytes).as_bytes())
}

fn trash_dest(root: &Path, rel: &str, seq: u64) -> PathBuf {
    let flat = rel.replace('/', "_");
    root.join(TRASH).join(format!("{seq}-{flat}"))
}

fn move_to_trash(root: &Path, rel: &str, seq: u64) -> bool {
    let src = join_rel(root, rel);
    if !src.is_file() {
        return false;
    }
    let dst = trash_dest(root, rel, seq);
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::rename(&src, &dst);
    true
}

fn copy_file(from: &Path, to: &Path) {
    if from == to {
        return; // fs::copy onto itself would truncate the source
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::copy(from, to).unwrap();
}

struct Harness {
    root_a: PathBuf,
    root_b: PathBuf,
    db_a: SyncDb,
    db_b: SyncDb,
    seq: u64,
}

impl Harness {
    fn debug_on() -> bool {
        std::env::var("PB_SYNC_DEBUG").is_ok()
    }

    fn sync_cycle(&mut self) {
        let scan_a = scan_dir(&self.root_a).unwrap();
        let scan_b = scan_dir(&self.root_b).unwrap();
        if Self::debug_on() {
            eprintln!("CYCLE before A={scan_a:?} B={scan_b:?}");
        }
        // Everything present before the cycle must survive it somewhere
        // (main, conflict copy, or trash) on either side.
        let before: HashSet<String> = scan_a
            .iter()
            .chain(scan_b.iter())
            .map(|e| e.blake3.clone())
            .collect();
        self.db_a.observe_scan(&scan_a).unwrap();
        self.db_b.observe_scan(&scan_b).unwrap();
        let local = self.db_a.records().unwrap();
        let remote = self.db_b.records().unwrap();
        let actions = reconcile(&local, &remote, DEV_A, DEV_B);
        if Self::debug_on() {
            eprintln!("CYCLE actions={actions:?}");
            eprintln!("CYCLE local={local:?}");
            eprintln!("CYCLE remote={remote:?}");
        }
        for action in actions {
            self.apply(action, &local, &remote);
        }
        if Self::debug_on() {
            eprintln!(
                "CYCLE after A={:?} B={:?}",
                self.main_files(&self.root_a.clone()),
                self.main_files(&self.root_b.clone())
            );
        }
        let surviving: HashSet<String> = self
            .all_hashes_incl_trash(&self.root_a.clone())
            .union(&self.all_hashes_incl_trash(&self.root_b.clone()))
            .cloned()
            .collect();
        for hash in &before {
            assert!(
                surviving.contains(hash),
                "sync cycle lost content {hash} (before={before:?}, actions applied)"
            );
        }
    }

    fn set_both(&self, rec: &FileRecord) {
        self.db_a.record(rec).unwrap();
        self.db_b.record(rec).unwrap();
    }

    fn apply(
        &mut self,
        action: Action,
        local: &std::collections::HashMap<String, FileRecord>,
        remote: &std::collections::HashMap<String, FileRecord>,
    ) {
        self.seq += 1;
        match action {
            Action::Push { path } => {
                move_to_trash(&self.root_b, &path, self.seq);
                copy_file(
                    &join_rel(&self.root_a, &path),
                    &join_rel(&self.root_b, &path),
                );
                let w = local.get(&path).unwrap();
                self.set_both(&synced_record(w, remote.get(&path)));
            }
            Action::Pull { path } => {
                move_to_trash(&self.root_a, &path, self.seq);
                copy_file(
                    &join_rel(&self.root_b, &path),
                    &join_rel(&self.root_a, &path),
                );
                let w = remote.get(&path).unwrap();
                self.set_both(&synced_record(w, local.get(&path)));
            }
            Action::DeleteRemote { path } => {
                move_to_trash(&self.root_b, &path, self.seq);
                let t = synced_tombstone(local.get(&path).unwrap(), remote.get(&path));
                self.set_both(&t);
            }
            Action::DeleteLocal { path } => {
                move_to_trash(&self.root_a, &path, self.seq);
                let t = synced_tombstone(remote.get(&path).unwrap(), local.get(&path));
                self.set_both(&t);
            }
            Action::RenameRemote { from, to } => {
                let src = join_rel(&self.root_b, &from);
                let dst = join_rel(&self.root_b, &to);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).unwrap();
                }
                if dst.is_file() {
                    move_to_trash(&self.root_b, &to, self.seq);
                }
                if src.is_file() {
                    fs::rename(&src, &dst).unwrap();
                }
                let w = local.get(&to).unwrap();
                let merged = synced_record(w, Some(local.get(&from).unwrap()));
                let mut rec = merged;
                rec.rel_path.clone_from(&to);
                self.db_a.remove_record(&from).unwrap();
                self.db_b.remove_record(&from).unwrap();
                self.set_both(&rec);
            }
            Action::RenameLocal { from, to } => {
                let src = join_rel(&self.root_a, &from);
                let dst = join_rel(&self.root_a, &to);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).unwrap();
                }
                if dst.is_file() {
                    move_to_trash(&self.root_a, &to, self.seq);
                }
                if src.is_file() {
                    fs::rename(&src, &dst).unwrap();
                }
                let w = remote.get(&to).unwrap();
                let merged = synced_record(w, Some(remote.get(&from).unwrap()));
                let mut rec = merged;
                rec.rel_path.clone_from(&to);
                self.db_a.remove_record(&from).unwrap();
                self.db_b.remove_record(&from).unwrap();
                self.set_both(&rec);
            }
            Action::Conflict {
                path,
                winner,
                conflict_path,
            } => {
                let (winner_rec, loser_rec, winner_root, loser_root) = match winner {
                    Side::Local => (
                        local.get(&path).unwrap().clone(),
                        remote.get(&path).unwrap().clone(),
                        &self.root_a.clone(),
                        &self.root_b.clone(),
                    ),
                    Side::Remote => (
                        remote.get(&path).unwrap().clone(),
                        local.get(&path).unwrap().clone(),
                        &self.root_b.clone(),
                        &self.root_a.clone(),
                    ),
                };
                // Preserve loser content at the conflict path on both sides.
                let loser_src = join_rel(loser_root, &path);
                if loser_src.is_file() {
                    copy_file(&loser_src, &join_rel(&self.root_a, &conflict_path));
                    copy_file(&loser_src, &join_rel(&self.root_b, &conflict_path));
                }
                // Winner content takes the main path on both sides.
                let winner_src = join_rel(winner_root, &path);
                if winner_src.is_file() {
                    copy_file(&winner_src, &join_rel(&self.root_a, &path));
                    copy_file(&winner_src, &join_rel(&self.root_b, &path));
                }
                self.set_both(&synced_record(&winner_rec, Some(&loser_rec)));
                let mut conflict_rec = synced_record(&loser_rec, Some(&winner_rec));
                conflict_rec.rel_path.clone_from(&conflict_path);
                self.set_both(&conflict_rec);
            }
            Action::RecordBoth { path } => {
                if let (Some(l), Some(r)) = (local.get(&path), remote.get(&path)) {
                    if !l.tombstone {
                        self.set_both(&synced_record(l, Some(r)));
                    } else {
                        self.set_both(&synced_tombstone(l, Some(r)));
                    }
                }
            }
        }
    }

    fn main_files(&self, root: &Path) -> BTreeMap<String, String> {
        scan_dir(root)
            .unwrap()
            .into_iter()
            .map(|e| (e.rel_path, e.blake3))
            .collect()
    }

    fn all_hashes_incl_trash(&self, root: &Path) -> HashSet<String> {
        let mut out = HashSet::new();
        fn walk(dir: &Path, out: &mut HashSet<String>) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for entry in rd.flatten() {
                let p = entry.path();
                if entry.file_type().map(|f| f.is_dir()).unwrap_or(false) {
                    walk(&p, out);
                } else if entry.file_type().map(|f| f.is_file()).unwrap_or(false)
                    && let Ok(bytes) = fs::read(&p)
                {
                    out.insert(hash_of(&bytes));
                }
            }
        }
        walk(root, &mut out);
        out
    }
}

fn run_case(ops: &[(u8, u8, u8)]) {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let root_a = dir_a.path().join("a");
    let root_b = dir_b.path().join("b");
    fs::create_dir_all(&root_a).unwrap();
    fs::create_dir_all(&root_b).unwrap();
    let mut h = Harness {
        db_a: SyncDb::open(&dir_a.path().join("a.db"), DEV_A).unwrap(),
        db_b: SyncDb::open(&dir_b.path().join("b.db"), DEV_B).unwrap(),
        root_a: root_a.clone(),
        root_b: root_b.clone(),
        seq: 0,
    };

    for &(kind, a, b) in ops {
        let path = PATHS[(a as usize) % PATHS.len()];
        let on_a = b % 2 == 0;
        let root = if on_a { &root_a } else { &root_b };
        match kind % 4 {
            0 => {
                let content = CONTENTS[(b as usize) % CONTENTS.len()];
                let dest = join_rel(root, path);
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::write(&dest, content).unwrap();
            }
            1 => {
                let _ = fs::remove_file(join_rel(root, path));
            }
            2 => {
                let to_path = PATHS[(b as usize) % PATHS.len()];
                let from = join_rel(root, path);
                if from.is_file() && from != join_rel(root, to_path) {
                    let to = join_rel(root, to_path);
                    fs::create_dir_all(to.parent().unwrap()).unwrap();
                    let _ = fs::rename(&from, &to);
                }
            }
            _ => {
                h.sync_cycle();
            }
        }
    }
    h.sync_cycle();
    h.sync_cycle();

    let files_a = h.main_files(&root_a);
    let files_b = h.main_files(&root_b);
    assert_eq!(
        files_a, files_b,
        "replicas diverged: a={files_a:?} b={files_b:?}"
    );

    // Per-cycle survival is asserted inside sync_cycle; here just converge.
}

proptest! {
    #[test]
    fn random_ops_converge_without_loss(
        ops in proptest::collection::vec((0u8..4, 0u8..6, 0u8..8), 0..40)
    ) {
        run_case(&ops);
    }
}
