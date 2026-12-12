//! Local allowlisted remote-command registry and safe runner (no shell invocation).

use std::path::PathBuf;

use phonebridge_core::{
    commands::{AllowlistedCommand, is_valid_command_id, load_allowlist, to_wire_specs},
    proto::RemoteCommandSpec,
};
use tokio::process::Command;

pub struct CommandRegistry {
    commands: Vec<AllowlistedCommand>,
}

impl CommandRegistry {
    pub fn load_default_location() -> Self {
        let cfg = config_path();
        Self {
            commands: load_allowlist(cfg.as_deref()),
        }
    }

    pub fn list(&self) -> &[AllowlistedCommand] {
        &self.commands
    }

    pub fn wire_specs(&self) -> Vec<RemoteCommandSpec> {
        to_wire_specs(&self.commands)
    }

    pub async fn execute(&self, command_id: &str) -> (bool, String) {
        if !is_valid_command_id(command_id) {
            return (false, "invalid command_id".into());
        }
        let Some(cmd) = self.commands.iter().find(|c| c.id == command_id) else {
            return (false, format!("command '{command_id}' not in local allowlist"));
        };
        match Command::new(&cmd.program).args(&cmd.args).output().await {
            Ok(out) if out.status.success() => (true, format!("ran {}", cmd.label)),
            Ok(out) => (
                false,
                format!(
                    "{} exited with {}",
                    cmd.program,
                    out.status.code().unwrap_or(-1)
                ),
            ),
            Err(err) => (false, format!("failed to launch {}: {err}", cmd.program)),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("phonebridge/commands.json"));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config/phonebridge/commands.json"))
}

