//! Allowlisted local commands executable via `command_id` (no arbitrary shell strings).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::proto::RemoteCommandSpec;

/// A single locally allowlisted command definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowlistedCommand {
    pub id: String,
    pub label: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Validates a safe command identifier (`[a-zA-Z0-9_-]{1,64}`).
pub fn is_valid_command_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Default allowlist installed on Linux `phoned` when no custom file overrides it.
pub fn default_commands() -> Vec<AllowlistedCommand> {
    vec![
        AllowlistedCommand {
            id: "lock_screen".into(),
            label: "Lock screen".into(),
            program: "loginctl".into(),
            args: vec!["lock-session".into()],
        },
        AllowlistedCommand {
            id: "media_play_pause".into(),
            label: "Play / Pause media".into(),
            program: "playerctl".into(),
            args: vec!["play-pause".into()],
        },
        AllowlistedCommand {
            id: "volume_mute".into(),
            label: "Toggle mute".into(),
            program: "wpctl".into(),
            args: vec![
                "set-mute".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "toggle".into(),
            ],
        },
        AllowlistedCommand {
            id: "volume_up".into(),
            label: "Volume +5%".into(),
            program: "wpctl".into(),
            args: vec![
                "set-volume".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "5%+".into(),
            ],
        },
        AllowlistedCommand {
            id: "volume_down".into(),
            label: "Volume -5%".into(),
            program: "wpctl".into(),
            args: vec![
                "set-volume".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "5%-".into(),
            ],
        },
        AllowlistedCommand {
            id: "suspend".into(),
            label: "Suspend PC".into(),
            program: "systemctl".into(),
            args: vec!["suspend".into()],
        },
        AllowlistedCommand {
            id: "window_fullscreen".into(),
            label: "Fullscreen window".into(),
            program: "hyprctl".into(),
            args: vec![
                "dispatch".into(),
                "hl.dsp.window.fullscreen({ mode = 0 })".into(),
            ],
        },
        AllowlistedCommand {
            id: "window_maximize".into(),
            label: "Maximize window".into(),
            program: "hyprctl".into(),
            args: vec![
                "dispatch".into(),
                "hl.dsp.window.fullscreen({ mode = 1 })".into(),
            ],
        },
        AllowlistedCommand {
            id: "window_minimize".into(),
            label: "Minimize window".into(),
            program: "hyprctl".into(),
            args: vec![
                "dispatch".into(),
                "hl.dsp.window.move({ workspace = 'special:minimized', silent = true })".into(),
            ],
        },
        AllowlistedCommand {
            id: "window_restore_minimized".into(),
            label: "Toggle minimized".into(),
            program: "hyprctl".into(),
            args: vec![
                "dispatch".into(),
                "hl.dsp.workspace.toggle_special('minimized')".into(),
            ],
        },
    ]
}

/// Loads `~/.config/phonebridge/commands.json` if present, otherwise returns `default_commands()`.
/// Invalid entries (bad IDs, empty program, whitespace in program) are dropped.
pub fn load_allowlist(path: Option<&Path>) -> Vec<AllowlistedCommand> {
    let parsed: Option<Vec<AllowlistedCommand>> = path.and_then(|p| {
        let txt = std::fs::read_to_string(p).ok()?;
        serde_json::from_str(&txt).ok()
    });
    let raw = parsed.unwrap_or_else(default_commands);
    raw.into_iter()
        .filter(|c| {
            is_valid_command_id(&c.id)
                && !c.program.is_empty()
                && !c.program.chars().any(char::is_whitespace)
        })
        .collect()
}

/// Converts local allowlist definitions into wire specs (never leaking `program` or `args`).
pub fn to_wire_specs(cmds: &[AllowlistedCommand]) -> Vec<RemoteCommandSpec> {
    cmds.iter()
        .map(|c| RemoteCommandSpec {
            command_id: c.id.clone(),
            label: if c.label.is_empty() {
                c.id.clone()
            } else {
                c.label.clone()
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_or_shell_like_command_ids() {
        assert!(is_valid_command_id("lock_screen"));
        assert!(is_valid_command_id("vol-up-1"));
        assert!(!is_valid_command_id(""));
        assert!(!is_valid_command_id("rm -rf /"));
        assert!(!is_valid_command_id("lock;whoami"));
    }

    #[test]
    fn wire_specs_never_contain_program_or_args() {
        let defs = default_commands();
        let specs = to_wire_specs(&defs);
        assert_eq!(specs.len(), defs.len());
        assert_eq!(specs[0].command_id, "lock_screen");
        assert_eq!(specs[0].label, "Lock screen");
        let ids: Vec<&str> = specs.iter().map(|s| s.command_id.as_str()).collect();
        for expected in [
            "window_fullscreen",
            "window_maximize",
            "window_minimize",
            "window_restore_minimized",
        ] {
            assert!(
                ids.contains(&expected),
                "missing default command {expected}"
            );
        }
    }
}
