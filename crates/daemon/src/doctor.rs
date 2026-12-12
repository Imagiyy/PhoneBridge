//! System diagnostics (`phonectl doctor`) covering PipeWire, BlueZ, Wayland, Notifications, ADB, and scrcpy.

use std::process::Stdio;

use phonebridge_core::ipc::DoctorCheck;
use tokio::process::Command;
use zbus::{Connection as DbusConnection, Proxy};

use crate::{daemon::DaemonState, mirror::discover_v4l2_sinks};

/// Executes diagnostic checks across all desktop PhoneBridge integrations cleanly.
pub async fn run_doctor(state: &DaemonState) -> (Vec<DoctorCheck>, String) {
    let mut checks = Vec::new();

    // 1. Daemon / iroh + paired peers
    checks.push(state.doctor_peer_check().await);

    // 2. PipeWire & WirePlumber services + ofonod conflict check
    let pw_active = systemd_user_active("pipewire").await;
    let wp_active = systemd_user_active("wireplumber").await;
    let ofono_running = Command::new("pgrep")
        .args(["-x", "ofonod"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success());
    let wp_ver = cmd_first_line("wpctl", &["--version"]).await;
    checks.push(DoctorCheck {
        name: "pipewire_wireplumber".into(),
        ok: pw_active && wp_active && !ofono_running,
        status: if pw_active && wp_active && !ofono_running {
            "ok".into()
        } else {
            "warn".into()
        },
        detail: format!(
            "pipewire={}, wireplumber={}, ofonod={}{}",
            yes_no(pw_active),
            yes_no(wp_active),
            if ofono_running { "running (conflict!)" } else { "stopped" },
            wp_ver
                .map(|v| format!(" ({v})"))
                .unwrap_or_default()
        ),
        hint: if ofono_running {
            Some("Stop ofonod so PipeWire owns org.pipewire.Telephony exclusively.".into())
        } else if !pw_active || !wp_active {
            Some("Start pipewire and wireplumber user services: systemctl --user start pipewire wireplumber".into())
        } else {
            None
        },
    });

    // 3. Bluetooth & org.pipewire.Telephony HFP gateway
    let bt_active = systemd_system_active("bluetooth").await;
    let tel_snap = state.telephony_snapshot().await;
    let bt_hfp_ok = bt_active && tel_snap.gateway_path.is_some();
    checks.push(DoctorCheck {
        name: "bluetooth_hfp_telephony".into(),
        ok: bt_hfp_ok,
        status: if bt_hfp_ok {
            "ok".into()
        } else if bt_active {
            "warn".into()
        } else {
            "fail".into()
        },
        detail: format!(
            "bluetooth.service={}, bt_phone={}, a2dp={}, media_target={:?}, gateway={}, sco_state={}, call_target={:?}",
            yes_no(bt_active),
            yes_no(tel_snap.bluetooth_connected),
            if tel_snap.a2dp_connected { "laptop" } else { "phone/off" },
            tel_snap.media_audio_target,
            tel_snap.gateway_path.as_deref().unwrap_or("none"),
            tel_snap.sco_state.as_deref().unwrap_or("n/a"),
            tel_snap.audio_target
        ),
        hint: if !bt_active {
            Some("Enable Bluetooth: sudo systemctl start bluetooth".into())
        } else if tel_snap.gateway_path.is_none() {
            Some("Connect your phone over Bluetooth HFP/Hands-Free for laptop-routed calls.".into())
        } else {
            None
        },
    });

    // 4. Desktop Notifications server capabilities (inline-reply + actions)
    checks.push(check_notifications().await);

    // 5. Wayland Clipboard & Virtual Input
    checks.push(state.doctor_wayland_check());

    // 6. scrcpy + ADB + v4l2loopback
    let scrcpy_ver = cmd_first_line("scrcpy", &["--version"]).await;
    let adb_ready = check_adb_ready().await;
    let (sinks, loopback) = discover_v4l2_sinks();
    let lb_count = sinks.iter().filter(|s| s.is_loopback).count();
    checks.push(DoctorCheck {
        name: "scrcpy_adb_webcam".into(),
        ok: scrcpy_ver.is_some() && adb_ready.is_some(),
        status: if scrcpy_ver.is_some() && adb_ready.is_some() {
            "ok".into()
        } else {
            "warn".into()
        },
        detail: format!(
            "scrcpy={}, adb={}, v4l2loopback={} ({} sink(s))",
            scrcpy_ver.as_deref().unwrap_or("missing"),
            adb_ready.as_deref().unwrap_or("no authorized device"),
            yes_no(loopback),
            lb_count
        ),
        hint: if adb_ready.is_none() {
            Some("Connect USB ADB or pair Wireless Debugging to mirror apps/screen.".into())
        } else if !loopback {
            Some("Optional virtual webcam sink: sudo dnf install akmod-v4l2loopback v4l2loopback && sudo modprobe v4l2loopback exclusive_caps=1 card_label=\"PhoneBridge Camera\"".into())
        } else {
            None
        },
    });

    let passed = checks.iter().filter(|c| c.ok).count();
    let total = checks.len();
    let summary = format!("{passed}/{total} checks passed");
    (checks, summary)
}

async fn check_notifications() -> DoctorCheck {
    let Ok(conn) = DbusConnection::session().await else {
        return DoctorCheck {
            name: "notifications".into(),
            ok: false,
            status: "fail".into(),
            detail: "cannot connect to session D-Bus".into(),
            hint: None,
        };
    };
    let Ok(proxy) = Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    else {
        return DoctorCheck {
            name: "notifications".into(),
            ok: false,
            status: "fail".into(),
            detail: "org.freedesktop.Notifications proxy failed".into(),
            hint: None,
        };
    };

    let info = proxy
        .call::<_, _, (String, String, String, String)>("GetServerInformation", &())
        .await;
    let caps = proxy
        .call::<_, _, Vec<String>>("GetCapabilities", &())
        .await
        .unwrap_or_default();
    let has_actions = caps.iter().any(|c| c == "actions");
    let has_reply = caps.iter().any(|c| c == "inline-reply");

    match info {
        Ok((name, _vendor, ver, _spec)) => DoctorCheck {
            name: "notifications".into(),
            ok: has_actions,
            status: if has_actions && has_reply {
                "ok".into()
            } else {
                "warn".into()
            },
            detail: format!(
                "{name} {ver} (actions={}, inline-reply={})",
                yes_no(has_actions),
                yes_no(has_reply)
            ),
            hint: if !has_actions || !has_reply {
                Some("Notification server lacks actions or inline-reply capability.".into())
            } else {
                None
            },
        },
        Err(err) => DoctorCheck {
            name: "notifications".into(),
            ok: false,
            status: "fail".into(),
            detail: format!("GetServerInformation failed: {err}"),
            hint: Some("Ensure Noctalia or a freedesktop notification daemon is running.".into()),
        },
    }
}

async fn systemd_user_active(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", unit])
        .status()
        .await
        .is_ok_and(|s| s.success())
}

async fn systemd_system_active(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .await
        .is_ok_and(|s| s.success())
}

async fn cmd_first_line(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

async fn check_adb_ready() -> Option<String> {
    let out = Command::new("adb").args(["devices"]).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let ready: Vec<&str> = text
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            let status = parts.next()?;
            (status == "device").then_some(serial)
        })
        .collect();
    if ready.is_empty() {
        None
    } else {
        Some(format!("{} device(s) ({})", ready.len(), ready[0]))
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

