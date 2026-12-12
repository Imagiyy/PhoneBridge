//! Android app metadata, validated XDG `.desktop` entry generation, and scrcpy session types.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sanitize::{sanitize_desktop_text, validate_package_name};

/// Metadata for a launchable Android app synced from a paired device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AndroidAppSummary {
    pub endpoint_id: String,
    pub package_name: String,
    pub label: String,
    pub icon_path: Option<String>,
}

/// Kind of supervised `scrcpy` child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrcpySessionKind {
    App,
    Mirror,
    Webcam,
}

/// Active supervised `scrcpy` process description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrcpySessionSummary {
    pub session_id: String,
    pub kind: ScrcpySessionKind,
    pub target: String,
    pub label: String,
    pub pid: u32,
    pub window_class: Option<String>,
}

/// Discovered V4L2 video output candidate for `scrcpy --v4l2-sink`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct V4l2SinkInfo {
    pub device_path: String,
    pub label: String,
    pub is_loopback: bool,
}

/// Desktop filename for a generated Android app launcher (`android-<pkg>.desktop`).
pub fn desktop_entry_filename(pkg: &str) -> Result<String, &'static str> {
    let valid = validate_package_name(pkg)?;
    Ok(format!("android-{valid}.desktop"))
}

/// Wayland/SDL `StartupWMClass` and `SDL_APP_ID` (`android.<pkg>`).
pub fn desktop_wm_class(pkg: &str) -> Result<String, &'static str> {
    let valid = validate_package_name(pkg)?;
    Ok(format!("android.{valid}"))
}

/// Cached icon filename (`android-<pkg>.png`).
pub fn icon_filename(pkg: &str) -> Result<String, &'static str> {
    let valid = validate_package_name(pkg)?;
    Ok(format!("android-{valid}.png"))
}

/// Quotes an argument token per the XDG Desktop Entry Exec specification when needed.
fn quote_desktop_exec_arg(raw: &str) -> Result<String, &'static str> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control() || c == '\0') {
        return Err("invalid exec path");
    }
    if !raw
        .chars()
        .any(|c| c.is_whitespace() || "\"'`$\\><~|&;*?()#!".contains(c))
    {
        return Ok(raw.to_string());
    }
    let mut out = String::from("\"");
    for ch in raw.chars() {
        if matches!(ch, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    Ok(out)
}

/// Renders an XDG `.desktop` entry that launches an Android app via `phonectl launch-app <pkg>`.
pub fn render_desktop_entry(
    label: &str,
    pkg: &str,
    exec_bin: &Path,
    icon_name: &str,
) -> Result<String, &'static str> {
    let valid_pkg = validate_package_name(pkg)?;
    let wm_class = desktop_wm_class(valid_pkg)?;
    let safe_label = sanitize_desktop_text(label, valid_pkg);
    let safe_icon = sanitize_desktop_text(icon_name, "phone");
    let exec_quoted = quote_desktop_exec_arg(&exec_bin.to_string_lossy())?;

    Ok(format!(
        "[Desktop Entry]\n\
         Version=1.0\n\
         Type=Application\n\
         Name={safe_label}\n\
         Comment=Launch {safe_label} on your phone via PhoneBridge\n\
         Exec={exec_quoted} launch-app {valid_pkg}\n\
         Icon={safe_icon}\n\
         Terminal=false\n\
         StartupNotify=false\n\
         StartupWMClass={wm_class}\n\
         Categories=PhoneBridge;Utility;\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_desktop_entry_and_wm_class() {
        let content = render_desktop_entry(
            "Settings\nExec=evil",
            "com.android.settings",
            Path::new("/home/abrar/.local/bin/phonectl"),
            "android-com.android.settings",
        )
        .unwrap();
        assert!(content.contains("Name=Settings Exec=evil\n"));
        assert!(content.contains("Exec=/home/abrar/.local/bin/phonectl launch-app com.android.settings\n"));
        assert!(content.contains("StartupWMClass=android.com.android.settings\n"));
        assert!(content.contains("Icon=android-com.android.settings\n"));
    }

    #[test]
    fn rejects_invalid_package_in_desktop_helpers() {
        assert!(desktop_entry_filename("../evil").is_err());
        assert!(desktop_wm_class("bad pkg").is_err());
        assert!(render_desktop_entry("App", "singleword", Path::new("/usr/bin/phonectl"), "phone").is_err());
    }
}

