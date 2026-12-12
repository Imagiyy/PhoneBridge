//! Phase 4 `scrcpy` process supervision, Android app `.desktop` + icon sync, and V4L2 camera probing.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use phonebridge_core::{
    apps::{
        AndroidAppSummary, ScrcpySessionKind, ScrcpySessionSummary, V4l2SinkInfo,
        desktop_entry_filename, desktop_wm_class, icon_filename, render_desktop_entry,
    },
    proto::AndroidAppList,
    sanitize::{is_valid_png_icon, sanitize_desktop_text, validate_package_name},
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    sync::{Mutex, RwLock, oneshot},
};
use tracing::{info, warn};

const V4L2_SETUP_HELP: &str = "No v4l2loopback virtual camera device detected. To create one on Fedora: sudo dnf install akmod-v4l2loopback v4l2loopback && sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"PhoneBridge Camera\"";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAppRecord {
    package_name: String,
    label: String,
    icon_path: Option<String>,
}

struct ManagedSession {
    summary: ScrcpySessionSummary,
    stop_tx: Option<oneshot::Sender<()>>,
}

/// Manages synced Android `.desktop` launchers and supervised `scrcpy` child processes.
pub struct MirrorManager {
    state_dir: PathBuf,
    applications_dir: PathBuf,
    icons_dir: PathBuf,
    phonectl_bin: PathBuf,
    catalog: RwLock<HashMap<String, Vec<AndroidAppSummary>>>,
    staging: Mutex<HashMap<String, Vec<AndroidAppSummary>>>,
    sessions: Arc<Mutex<HashMap<String, ManagedSession>>>,
}

impl MirrorManager {
    /// Initializes storage paths and loads any previously synced Android app catalogs.
    pub fn new(state_dir: &Path) -> Self {
        let data_home = xdg_data_home();
        let applications_dir = data_home.join("applications");
        let icons_dir = data_home.join("icons/hicolor/128x128/apps");
        let phonectl_bin = resolve_phonectl_bin();

        let mgr = Self {
            state_dir: state_dir.to_path_buf(),
            applications_dir,
            icons_dir,
            phonectl_bin,
            catalog: RwLock::new(HashMap::new()),
            staging: Mutex::new(HashMap::new()),
            sessions: Arc::new(Mutex::new(HashMap::new())),
        };
        if let Err(err) = mgr.load_persisted_catalogs_blocking() {
            warn!("failed to load persisted Android app catalogs: {err}");
        }
        mgr
    }

    fn catalog_root(&self) -> PathBuf {
        self.state_dir.join("apps")
    }

    fn load_persisted_catalogs_blocking(&self) -> Result<()> {
        let root = self.catalog_root();
        if !root.exists() {
            return Ok(());
        }
        let Ok(mut map) = self.catalog.try_write() else {
            return Ok(());
        };
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let endpoint_id = entry.file_name().to_string_lossy().to_string();
            let json_path = entry.path().join("catalog.json");
            if !json_path.exists() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&json_path) else {
                continue;
            };
            let Ok(records) = serde_json::from_str::<Vec<StoredAppRecord>>(&raw) else {
                continue;
            };
            let list = records
                .into_iter()
                .filter_map(|r| {
                    validate_package_name(&r.package_name).ok()?;
                    Some(AndroidAppSummary {
                        endpoint_id: endpoint_id.clone(),
                        package_name: r.package_name,
                        label: sanitize_desktop_text(&r.label, "Android App"),
                        icon_path: r.icon_path,
                    })
                })
                .collect::<Vec<_>>();
            map.insert(endpoint_id, list);
        }
        Ok(())
    }

    /// Processes a synced [`AndroidAppList`] batch, saving validated icons and `.desktop` entries.
    pub async fn apply_app_catalog_batch(
        &self,
        endpoint_id: &str,
        batch: AndroidAppList,
    ) -> Result<Option<usize>> {
        fs::create_dir_all(&self.applications_dir)?;
        fs::create_dir_all(&self.icons_dir)?;
        let safe_ep = endpoint_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>();
        if safe_ep.is_empty() {
            bail!("invalid endpoint id");
        }
        let ep_dir = self.catalog_root().join(&safe_ep);
        fs::create_dir_all(&ep_dir)?;

        let mut parsed = Vec::with_capacity(batch.apps.len());
        for entry in batch.apps {
            let Ok(pkg) = validate_package_name(&entry.package_name) else {
                warn!("skipping invalid Android package name in app catalog");
                continue;
            };
            let label = sanitize_desktop_text(&entry.label, pkg);
            let mut icon_path = None;

            if is_valid_png_icon(&entry.icon_png) {
                let png_name = icon_filename(pkg).map_err(anyhow::Error::msg)?;
                let target_png = self.icons_dir.join(png_name);
                if fs::write(&target_png, &entry.icon_png).is_ok() {
                    let _ = fs::set_permissions(&target_png, fs::Permissions::from_mode(0o644));
                    icon_path = Some(target_png.display().to_string());
                }
            } else {
                let existing_png =
                    self.icons_dir
                        .join(icon_filename(pkg).map_err(anyhow::Error::msg)?);
                if existing_png.exists() {
                    icon_path = Some(existing_png.display().to_string());
                }
            }

            let icon_key = icon_path.as_deref().unwrap_or("phone");
            let desktop_content =
                render_desktop_entry(&label, pkg, &self.phonectl_bin, icon_key)
                    .map_err(anyhow::Error::msg)?;
            let desktop_name = desktop_entry_filename(pkg).map_err(anyhow::Error::msg)?;
            let desktop_path = self.applications_dir.join(desktop_name);
            fs::write(&desktop_path, desktop_content)?;
            let _ = fs::set_permissions(&desktop_path, fs::Permissions::from_mode(0o644));

            parsed.push(AndroidAppSummary {
                endpoint_id: safe_ep.clone(),
                package_name: pkg.to_string(),
                label,
                icon_path,
            });
        }

        let finalized_count = {
            let mut st = self.staging.lock().await;
            let buf = st.entry(safe_ep.clone()).or_default();
            if batch.clear_existing {
                buf.clear();
            }
            buf.extend(parsed);
            if batch.has_more {
                None
            } else {
                let mut completed = std::mem::take(buf);
                completed.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
                Some(completed)
            }
        };

        let Some(mut completed) = finalized_count else {
            return Ok(None);
        };

        // Deduplicate by package name while preserving sorted order.
        let mut seen = HashSet::new();
        completed.retain(|app| seen.insert(app.package_name.clone()));

        // Clean up desktop & icon entries previously owned by this endpoint if uninstalled on phone.
        let previous_pkgs: Vec<String> = {
            let guard = self.catalog.read().await;
            guard
                .get(&safe_ep)
                .map(|list| list.iter().map(|a| a.package_name.clone()).collect())
                .unwrap_or_default()
        };
        for old_pkg in previous_pkgs {
            if !seen.contains(&old_pkg) {
                if let Ok(df) = desktop_entry_filename(&old_pkg) {
                    let _ = fs::remove_file(self.applications_dir.join(df));
                }
                if let Ok(ic) = icon_filename(&old_pkg) {
                    let _ = fs::remove_file(self.icons_dir.join(ic));
                }
            }
        }

        let stored: Vec<StoredAppRecord> = completed
            .iter()
            .map(|a| StoredAppRecord {
                package_name: a.package_name.clone(),
                label: a.label.clone(),
                icon_path: a.icon_path.clone(),
            })
            .collect();
        fs::write(
            ep_dir.join("catalog.json"),
            serde_json::to_vec_pretty(&stored)?,
        )?;

        let count = completed.len();
        self.catalog.write().await.insert(safe_ep, completed);
        self.refresh_desktop_caches().await;
        Ok(Some(count))
    }

    async fn refresh_desktop_caches(&self) {
        let apps_dir = self.applications_dir.clone();
        let icon_root = self
            .icons_dir
            .parent()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let _ = Command::new("update-desktop-database")
            .arg(&apps_dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        if let Some(root) = icon_root {
            let _ = Command::new("gtk-update-icon-cache")
                .args(["-q", "-f", "-t"])
                .arg(root)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }

    /// Lists synced apps, optionally filtered to one peer endpoint.
    pub async fn list_apps(&self, endpoint_id: Option<&str>) -> Vec<AndroidAppSummary> {
        let guard = self.catalog.read().await;
        let mut out: Vec<AndroidAppSummary> = match endpoint_id {
            Some(ep) => guard.get(ep).cloned().unwrap_or_default(),
            None => guard.values().flatten().cloned().collect(),
        };
        out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
        out
    }

    /// Looks up a friendly label for a package name from cached catalogs.
    async fn lookup_app_label(&self, pkg: &str) -> String {
        let guard = self.catalog.read().await;
        for list in guard.values() {
            if let Some(found) = list.iter().find(|a| a.package_name == pkg) {
                return found.label.clone();
            }
        }
        pkg.to_string()
    }

    /// Launches a single Android app in a dedicated virtual display window via supervised `scrcpy`.
    pub async fn launch_app(&self, raw_pkg: &str) -> Result<ScrcpySessionSummary> {
        let pkg = validate_package_name(raw_pkg).map_err(anyhow::Error::msg)?;
        let session_id = format!("app:{pkg}");
        let wm_class = desktop_wm_class(pkg).map_err(anyhow::Error::msg)?;

        if let Some(existing) = self.existing_session(&session_id).await {
            if try_focus_hyprland_window(&wm_class).await {
                return Ok(existing);
            }
            // Window no longer present on compositor; clean up stale session and relaunch.
            let _ = self.stop_session(Some(&session_id)).await;
        }

        let serial = resolve_adb_serial().await?;
        let raw_label = self.lookup_app_label(pkg).await;
        let label = sanitize_desktop_text(&raw_label, pkg);
        let args = vec![
            "-s".to_string(),
            serial,
            "--new-display".to_string(),
            "-x".to_string(),
            "--keep-active".to_string(),
            format!("--start-app={pkg}"),
            format!("--window-title={label}"),
        ];
        self.spawn_scrcpy(
            session_id,
            ScrcpySessionKind::App,
            pkg.to_string(),
            label,
            Some(wm_class.clone()),
            &args,
            &[("SDL_APP_ID", &wm_class)],
        )
        .await
    }

    /// Starts full-device screen mirroring via supervised `scrcpy`.
    pub async fn start_mirror(&self, keep_awake: bool) -> Result<ScrcpySessionSummary> {
        let session_id = "mirror:screen".to_string();
        let wm_class = "com.phonebridge.mirror".to_string();
        if let Some(existing) = self.existing_session(&session_id).await {
            if try_focus_hyprland_window(&wm_class).await {
                return Ok(existing);
            }
            let _ = self.stop_session(Some(&session_id)).await;
        }

        let serial = resolve_adb_serial().await?;
        let mut args = vec![
            "-s".to_string(),
            serial,
            "-x".to_string(),
            "--window-title=PhoneBridge Mirror".to_string(),
        ];
        if keep_awake {
            args.push("--keep-active".to_string());
        }
        self.spawn_scrcpy(
            session_id,
            ScrcpySessionKind::Mirror,
            "screen".to_string(),
            "PhoneBridge Mirror".to_string(),
            Some(wm_class.clone()),
            &args,
            &[("SDL_APP_ID", &wm_class)],
        )
        .await
    }

    /// Starts phone camera streaming either to a `v4l2loopback` `/dev/videoN` sink or preview window.
    pub async fn start_webcam(
        &self,
        requested_sink: Option<String>,
        facing: Option<String>,
        camera_size: Option<String>,
        preview_window: bool,
    ) -> Result<ScrcpySessionSummary> {
        let session_id = "webcam:camera".to_string();
        let _ = self.stop_session(Some(&session_id)).await;

        let (sinks, loopback_loaded) = discover_v4l2_sinks();
        let chosen_sink = match requested_sink {
            Some(explicit) => {
                validate_v4l2_path(&explicit)?;
                if !Path::new(&explicit).exists() {
                    bail!("{explicit} does not exist. {V4L2_SETUP_HELP}");
                }
                Some(explicit)
            }
            None => sinks
                .iter()
                .find(|s| s.is_loopback)
                .map(|s| s.device_path.clone()),
        };

        if chosen_sink.is_none() && !preview_window {
            let reason = if loopback_loaded {
                "No writable virtual V4L2 device node found; pass --sink /dev/videoN or --preview."
            } else {
                V4L2_SETUP_HELP
            };
            bail!("{reason}");
        }

        let serial = resolve_adb_serial().await?;
        let mut args = vec![
            "-s".to_string(),
            serial,
            "--video-source=camera".to_string(),
            "--no-audio".to_string(),
        ];
        if let Some(ref f) = facing {
            let trimmed = f.trim().to_ascii_lowercase();
            if trimmed != "front" && trimmed != "back" {
                bail!("camera facing must be 'front' or 'back'");
            }
            args.push(format!("--camera-facing={trimmed}"));
        }
        if let Some(ref sz) = camera_size {
            validate_camera_size(sz)?;
            args.push(format!("--camera-size={}", sz.trim()));
        }

        let (target, label, window_class, envs): (
            String,
            String,
            Option<String>,
            Vec<(&str, &str)>,
        ) = if let Some(ref sink) = chosen_sink {
            args.push(format!("--v4l2-sink={sink}"));
            if !preview_window {
                args.push("--no-video-playback".to_string());
            }
            (
                sink.clone(),
                format!("Phone Webcam ({sink})"),
                None,
                Vec::new(),
            )
        } else {
            args.push("--window-title=PhoneBridge Camera".to_string());
            (
                "preview".to_string(),
                "PhoneBridge Camera Preview".to_string(),
                Some("com.phonebridge.camera".to_string()),
                vec![("SDL_APP_ID", "com.phonebridge.camera")],
            )
        };

        self.spawn_scrcpy(
            session_id,
            ScrcpySessionKind::Webcam,
            target,
            label,
            window_class,
            &args,
            &envs,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn spawn_scrcpy(
        &self,
        session_id: String,
        kind: ScrcpySessionKind,
        target: String,
        label: String,
        window_class: Option<String>,
        args: &[String],
        envs: &[(&str, &str)],
    ) -> Result<ScrcpySessionSummary> {
        let mut cmd = Command::new("scrcpy");
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in envs {
            cmd.env(k, v);
        }

        let mut child: Child = cmd
            .spawn()
            .context("failed to spawn scrcpy (is scrcpy 5.x installed?)")?;
        let pid = child.id().unwrap_or(0);
        let stderr_lines: Arc<Mutex<VecDeque<String>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(12)));

        if let Some(stderr) = child.stderr.take() {
            let log_buf = stderr_lines.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let clean = line.trim().to_string();
                    if !clean.is_empty() {
                        let mut guard = log_buf.lock().await;
                        if guard.len() >= 12 {
                            guard.pop_front();
                        }
                        guard.push_back(clean);
                    }
                }
            });
        }

        let summary = ScrcpySessionSummary {
            session_id: session_id.clone(),
            kind,
            target,
            label,
            pid,
            window_class,
        };
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

        {
            let mut guard = self.sessions.lock().await;
            guard.insert(
                session_id.clone(),
                ManagedSession {
                    summary: summary.clone(),
                    stop_tx: Some(stop_tx),
                },
            );
        }

        let sessions_ref = self.sessions.clone();
        let sid_clone = session_id.clone();
        tokio::spawn(async move {
            tokio::select! {
                res = child.wait() => {
                    info!(session = %sid_clone, status = ?res, "scrcpy session exited");
                }
                _ = &mut stop_rx => {
                    if let Some(raw_pid) = child.id() {
                        let _ = std::process::Command::new("kill")
                            .args(["-TERM", &raw_pid.to_string()])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                    let waited = tokio::time::timeout(Duration::from_millis(900), child.wait()).await;
                    if waited.is_err() {
                        let _ = child.start_kill();
                        let _ = child.wait().await;
                    }
                    info!(session = %sid_clone, "scrcpy session stopped");
                }
            }
            sessions_ref.lock().await.remove(&sid_clone);
        });

        // Wait briefly so immediate startup failures (no ADB, camera busy, bad app) surface cleanly.
        tokio::time::sleep(Duration::from_millis(450)).await;
        if self.existing_session(&session_id).await.is_none() {
            let lines = stderr_lines.lock().await;
            let detail = lines
                .iter()
                .rev()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            if detail.is_empty() {
                bail!("scrcpy exited immediately");
            }
            bail!("scrcpy failed: {detail}");
        }

        Ok(summary)
    }

    async fn existing_session(&self, session_id: &str) -> Option<ScrcpySessionSummary> {
        let guard = self.sessions.lock().await;
        guard.get(session_id).map(|m| m.summary.clone())
    }

    /// Lists currently supervised `scrcpy` sessions.
    pub async fn list_sessions(&self) -> Vec<ScrcpySessionSummary> {
        let guard = self.sessions.lock().await;
        let mut out: Vec<ScrcpySessionSummary> =
            guard.values().map(|m| m.summary.clone()).collect();
        out.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        out
    }

    /// Stops one supervised `scrcpy` session (or all when `session_id` is `None`).
    pub async fn stop_session(&self, session_id: Option<&str>) -> usize {
        let mut guard = self.sessions.lock().await;
        let keys: Vec<String> = match session_id {
            Some(id) => guard.contains_key(id).then(|| vec![id.to_string()]).unwrap_or_default(),
            None => guard.keys().cloned().collect(),
        };
        let mut stopped = 0usize;
        for k in keys {
            if let Some(mut entry) = guard.remove(&k) {
                if let Some(tx) = entry.stop_tx.take() {
                    let _ = tx.send(());
                    stopped += 1;
                }
            }
        }
        stopped
    }
}

/// Discovers V4L2 video nodes and whether `v4l2loopback` virtual devices exist.
pub fn discover_v4l2_sinks() -> (Vec<V4l2SinkInfo>, bool) {
    let mut sinks = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/video4linux") else {
        return (sinks, false);
    };
    let mut loopback_loaded = Path::new("/sys/module/v4l2loopback").exists()
        || Path::new("/sys/devices/virtual/video4linux").exists();

    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        if !fname.starts_with("video") {
            continue;
        }
        let dev_path = format!("/dev/{fname}");
        let label = fs::read_to_string(entry.path().join("name"))
            .unwrap_or_else(|_| fname.clone())
            .trim()
            .to_string();
        let is_loopback = fs::canonicalize(entry.path())
            .map(|p| p.to_string_lossy().contains("/virtual/"))
            .unwrap_or(false)
            || label.to_ascii_lowercase().contains("loopback")
            || label.to_ascii_lowercase().contains("phonebridge");
        if is_loopback {
            loopback_loaded = true;
        }
        sinks.push(V4l2SinkInfo {
            device_path: dev_path,
            label,
            is_loopback,
        });
    }
    sinks.sort_by(|a, b| a.device_path.cmp(&b.device_path));
    (sinks, loopback_loaded)
}

pub fn v4l2_setup_help_message(loopback_loaded: bool) -> Option<String> {
    if loopback_loaded {
        None
    } else {
        Some(V4L2_SETUP_HELP.to_string())
    }
}

async fn resolve_adb_serial() -> Result<String> {
    let out = Command::new("adb")
        .args(["devices", "-l"])
        .output()
        .await
        .context("failed to run `adb devices -l` (is android-tools installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("adb devices failed: {}", err.trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut ready = Vec::new();
    let mut unauth = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 {
            match cols[1] {
                "device" => ready.push(cols[0].to_string()),
                "unauthorized" => unauth.push(cols[0].to_string()),
                _ => {}
            }
        }
    }
    if let Some(usb) = ready.iter().find(|s| !s.contains(':')) {
        return Ok(usb.clone());
    }
    if let Some(first) = ready.into_iter().next() {
        return Ok(first);
    }
    if !unauth.is_empty() {
        bail!("ADB device {} is unauthorized; accept the RSA prompt on your phone", unauth[0]);
    }
    bail!("No ADB device attached (connect USB with USB debugging enabled, or pair Wireless Debugging with `adb`)")
}

async fn try_focus_hyprland_window(wm_class: &str) -> bool {
    let Ok(out) = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .await
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(clients) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else {
        return false;
    };
    let Some(addr) = clients.iter().find_map(|c| {
        let cls = c.get("class").and_then(|v| v.as_str()).unwrap_or("");
        if cls == wm_class {
            c.get("address").and_then(|v| v.as_str()).map(str::to_string)
        } else {
            None
        }
    }) else {
        return false;
    };
    if !addr.starts_with("0x") || !addr[2..].chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let lua_call = format!("hl.dsp.focus({{ window = 'address:{addr}' }})");
    Command::new("hyprctl")
        .args(["dispatch", &lua_call])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

fn validate_v4l2_path(raw: &str) -> Result<()> {
    let Some(suffix) = raw.strip_prefix("/dev/video") else {
        bail!("v4l2 sink must look like /dev/videoN");
    };
    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
        bail!("v4l2 sink must look like /dev/videoN");
    }
    Ok(())
}

fn validate_camera_size(raw: &str) -> Result<()> {
    let parts: Vec<&str> = raw.trim().split('x').collect();
    if parts.len() != 2 {
        bail!("camera size must be formatted as WIDTHxHEIGHT (e.g. 1280x720)");
    }
    let w: u32 = parts[0].parse().context("invalid camera width")?;
    let h: u32 = parts[1].parse().context("invalid camera height")?;
    if !(64..=8192).contains(&w) || !(64..=8192).contains(&h) {
        bail!("camera dimensions out of supported range");
    }
    Ok(())
}

fn xdg_data_home() -> PathBuf {
    if let Ok(d) = std::env::var("XDG_DATA_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/share")
}

fn resolve_phonectl_bin() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("phonectl");
            if candidate.exists() {
                return candidate;
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let local_bin = PathBuf::from(home).join(".local/bin/phonectl");
    if local_bin.exists() {
        local_bin
    } else {
        PathBuf::from("phonectl")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_v4l2_paths_and_sizes() {
        assert!(validate_v4l2_path("/dev/video2").is_ok());
        assert!(validate_v4l2_path("/dev/video10").is_ok());
        assert!(validate_v4l2_path("/tmp/video0").is_err());
        assert!(validate_v4l2_path("/dev/video2;id").is_err());
        assert!(validate_camera_size("1280x720").is_ok());
        assert!(validate_camera_size("1920x1080").is_ok());
        assert!(validate_camera_size("10x10").is_err());
        assert!(validate_camera_size("1280xabc").is_err());
    }
}
