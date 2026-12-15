//! Local allowlisted remote-command registry and safe runner (no shell invocation).

use std::path::PathBuf;

use phonebridge_core::{
    commands::{AllowlistedCommand, is_valid_command_id, load_allowlist, to_wire_specs},
    proto::RemoteCommandSpec,
};
use std::process::Stdio;

use tokio::process::Command;

/// How long to wait for an allowlisted command to finish before replying.
/// Commands still running after this (e.g. a launched app) keep running in the
/// background and are reported as started, so they never stall the peer's link.
const COMMAND_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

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
            return (
                false,
                format!("command '{command_id}' not in local allowlist"),
            );
        };
        let mut child = match Command::new(&cmd.program)
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(err) => return (false, format!("failed to launch {}: {err}", cmd.program)),
        };
        match tokio::time::timeout(COMMAND_WAIT, child.wait()).await {
            Ok(Ok(status)) if status.success() => (true, format!("ran {}", cmd.label)),
            Ok(Ok(status)) => (
                false,
                format!(
                    "{} exited with {}",
                    cmd.program,
                    status.code().unwrap_or(-1)
                ),
            ),
            Ok(Err(err)) => (false, format!("failed to wait for {}: {err}", cmd.program)),
            Err(_) => {
                // Still running: let it continue and reap it in the background.
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
                (true, format!("started {} (still running)", cmd.label))
            }
        }
    }
}

fn config_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("phonebridge/commands.json"));
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config/phonebridge/commands.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(id: &str, program: &str, args: &[&str]) -> AllowlistedCommand {
        AllowlistedCommand {
            id: id.into(),
            label: id.into(),
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[tokio::test]
    async fn reports_success_failure_and_unknown_commands() {
        let reg = CommandRegistry {
            commands: vec![cmd("ok", "true", &[]), cmd("bad", "false", &[])],
        };
        assert!(reg.execute("ok").await.0);
        assert!(!reg.execute("bad").await.0);
        assert!(!reg.execute("missing").await.0);
        assert!(!reg.execute("bad id!").await.0);
    }

    #[tokio::test(start_paused = true)]
    async fn long_running_command_is_reported_as_started() {
        let reg = CommandRegistry {
            commands: vec![cmd("slow", "sleep", &["30"])],
        };
        let (ok, msg) = reg.execute("slow").await;
        assert!(ok);
        assert!(msg.contains("still running"), "{msg}");
    }
}
