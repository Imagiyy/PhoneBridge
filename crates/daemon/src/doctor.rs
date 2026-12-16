//! System diagnostics (`phonectl doctor`) covering PipeWire, BlueZ, Wayland, and Notifications.

use std::{process::Stdio, time::Duration};

use phonebridge_core::ipc::DoctorCheck;
use tokio::process::Command;
use zbus::{Connection as DbusConnection, Proxy};

use crate::daemon::DaemonState;

const CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Executes diagnostic checks across all desktop PhoneBridge integrations cleanly.
pub async fn run_doctor(state: &DaemonState) -> (Vec<DoctorCheck>, String) {
    let (c_peer, c_pw, c_bt, c_notif, c_wl) = tokio::join!(
        check_peer(state),
        check_pipewire(),
        check_bluetooth_hfp(state),
        check_notifications(),
        async { state.doctor_wayland_check() }
    );
    let checks = vec![c_peer, c_pw, c_bt, c_notif, c_wl];

    let passed = checks.iter().filter(|c| c.ok).count();
    let total = checks.len();
    let summary = format!("{passed}/{total} checks passed");
    (checks, summary)
}

async fn check_peer(state: &DaemonState) -> DoctorCheck {
    match tokio::time::timeout(CHECK_TIMEOUT, state.doctor_peer_check()).await {
        Ok(c) => c,
        Err(_) => DoctorCheck {
            name: "daemon_iroh_peers".into(),
            ok: false,
            status: "warn".into(),
            detail: "timed out querying daemon peer state".into(),
            hint: Some("Restart phoned: systemctl --user restart phoned.service".into()),
        },
    }
}

async fn check_pipewire() -> DoctorCheck {
    let mut pgrep_cmd = Command::new("pgrep");
    pgrep_cmd
        .args(["-x", "ofonod"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let (pw_active, wp_active, ofono_running, wp_ver) = tokio::join!(
        systemd_user_active("pipewire"),
        systemd_user_active("wireplumber"),
        async {
            tokio::time::timeout(CHECK_TIMEOUT, pgrep_cmd.status())
                .await
                .is_ok_and(|res| res.is_ok_and(|s| s.success()))
        },
        cmd_first_line("wpctl", &["--version"]),
    );

    DoctorCheck {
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
            if ofono_running {
                "running (conflict!)"
            } else {
                "stopped"
            },
            wp_ver.map(|v| format!(" ({v})")).unwrap_or_default()
        ),
        hint: if ofono_running {
            Some("Stop ofonod so PipeWire owns org.pipewire.Telephony exclusively.".into())
        } else if !pw_active || !wp_active {
            Some(
                "Start pipewire and wireplumber user services: systemctl --user start pipewire wireplumber"
                    .into(),
            )
        } else {
            None
        },
    }
}

async fn check_bluetooth_hfp(state: &DaemonState) -> DoctorCheck {
    let (bt_active, tel_snap_res) = tokio::join!(
        systemd_system_active("bluetooth"),
        tokio::time::timeout(CHECK_TIMEOUT, state.telephony_snapshot())
    );
    let Ok(tel_snap) = tel_snap_res else {
        return DoctorCheck {
            name: "bluetooth_hfp_telephony".into(),
            ok: false,
            status: "warn".into(),
            detail: format!(
                "bluetooth.service={}, telephony D-Bus query timed out",
                yes_no(bt_active)
            ),
            hint: Some(
                "org.pipewire.Telephony (PipeWire >= 1.4) or BlueZ D-Bus did not respond in 3s."
                    .into(),
            ),
        };
    };

    let bt_hfp_ok = bt_active && tel_snap.gateway_path.is_some();
    DoctorCheck {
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
            if tel_snap.a2dp_connected {
                "laptop"
            } else {
                "phone/off"
            },
            tel_snap.media_audio_target,
            tel_snap.gateway_path.as_deref().unwrap_or("none"),
            tel_snap.sco_state.as_deref().unwrap_or("n/a"),
            tel_snap.audio_target
        ),
        hint: if !bt_active {
            Some("Enable Bluetooth: sudo systemctl start bluetooth".into())
        } else if tel_snap.gateway_path.is_none() {
            Some(
                "Connect your phone over Bluetooth HFP/Hands-Free for laptop-routed calls (requires PipeWire >= 1.4 for org.pipewire.Telephony)."
                    .into(),
            )
        } else {
            None
        },
    }
}

async fn check_notifications() -> DoctorCheck {
    match tokio::time::timeout(CHECK_TIMEOUT, check_notifications_inner()).await {
        Ok(c) => c,
        Err(_) => DoctorCheck {
            name: "notifications".into(),
            ok: false,
            status: "warn".into(),
            detail: "org.freedesktop.Notifications timed out after 3s".into(),
            hint: Some("Check that your desktop notification service is responsive.".into()),
        },
    }
}

async fn check_notifications_inner() -> DoctorCheck {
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
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "is-active", "--quiet", unit])
        .kill_on_drop(true);
    tokio::time::timeout(CHECK_TIMEOUT, cmd.status())
        .await
        .is_ok_and(|res| res.is_ok_and(|s| s.success()))
}

async fn systemd_system_active(unit: &str) -> bool {
    let mut cmd = Command::new("systemctl");
    cmd.args(["is-active", "--quiet", unit]).kill_on_drop(true);
    tokio::time::timeout(CHECK_TIMEOUT, cmd.status())
        .await
        .is_ok_and(|res| res.is_ok_and(|s| s.success()))
}

async fn cmd_first_line(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).kill_on_drop(true);
    let out = tokio::time::timeout(CHECK_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
