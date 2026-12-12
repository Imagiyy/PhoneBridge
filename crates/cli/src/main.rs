//! `phonectl` — CLI and JSON IPC client for `phoned`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use phonebridge_core::ipc::{IpcRequest, IpcResponse};
use qrcode::{QrCode, render::unicode};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

#[derive(Debug, Parser)]
#[command(name = "phonectl", about = "Control and query phoned")]
struct Cli {
    /// Override daemon socket path
    #[arg(long)]
    socket: Option<PathBuf>,

    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Show daemon status and local endpoint ID
    Status,
    /// Generate a single-use 2-minute QR pairing offer
    Pair,
    /// List paired devices and battery status
    Devices,
    /// Ping a paired device over the active Link
    Ping { endpoint_id: Option<String> },
    /// Revoke/unpair a device across every transport
    Unpair { endpoint_id: String },
    /// Enable or disable a per-device capability flag
    Capability {
        endpoint_id: String,
        name: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Show latest battery levels for paired devices
    Battery,
    /// Ring (or stop ringing) the paired phone
    Find {
        #[arg(long)]
        stop: bool,
        endpoint_id: Option<String>,
    },
    /// Send a file with resumable BLAKE3 verification
    Send {
        path: PathBuf,
        endpoint_id: Option<String>,
    },
    /// List active and recent file transfers
    Transfers,
    /// View or control media playback (status|play|pause|play_pause|next|previous|stop)
    Media {
        #[arg(default_value = "status")]
        action: String,
        endpoint_id: Option<String>,
    },
    /// List locally allowlisted remote commands
    Commands,
    /// Run a locally allowlisted command by ID
    RunCommand { command_id: String },
    /// Push text clipboard update to paired device(s)
    Clip {
        text: String,
        endpoint_id: Option<String>,
    },
    /// List or refresh synced Android apps for desktop launcher integration
    Apps {
        #[arg(long)]
        sync: bool,
        endpoint_id: Option<String>,
    },
    /// Launch a synced Android app in its own desktop window via scrcpy
    LaunchApp {
        package_name: String,
        endpoint_id: Option<String>,
    },
    /// Mirror phone screen in a supervised scrcpy window
    Mirror {
        #[arg(long)]
        no_keep_awake: bool,
        endpoint_id: Option<String>,
    },
    /// Stream phone camera to a v4l2loopback sink (or --preview window)
    Webcam {
        #[arg(long)]
        sink: Option<String>,
        #[arg(long)]
        facing: Option<String>,
        #[arg(long)]
        size: Option<String>,
        #[arg(long)]
        preview: bool,
        #[arg(long)]
        sinks: bool,
        endpoint_id: Option<String>,
    },
    /// List active supervised scrcpy sessions
    Sessions,
    /// Stop one or all supervised scrcpy sessions
    StopMirror { session_id: Option<String> },
}

fn default_socket_path() -> PathBuf {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        if !rt.is_empty() {
            return PathBuf::from(rt).join("phonebridge/phoned.sock");
        }
    }
    PathBuf::from("/tmp/phonebridge-phoned.sock")
}

async fn send_ipc(sock: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    let stream = UnixStream::connect(sock)
        .await
        .with_context(|| format!("failed to connect to phoned at {}", sock.display()))?;
    let (read_half, mut write_half) = stream.into_split();

    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    write_half.write_all(payload.as_bytes()).await?;
    write_half.flush().await?;

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let n = reader.read_line(&mut line).await?;
    if n == 0 {
        bail!("phoned closed IPC socket without response");
    }
    Ok(serde_json::from_str(line.trim())?)
}

fn render_human(resp: IpcResponse) -> Result<()> {
    match resp {
        IpcResponse::Status {
            endpoint_id,
            device_name,
            paired_count,
            connected_count,
        } => {
            println!("device:    {device_name}");
            println!("endpoint:  {endpoint_id}");
            println!("paired:    {paired_count}");
            println!("connected: {connected_count}");
        }
        IpcResponse::PairOffer { qr, qr_json, .. } => {
            let code = QrCode::new(qr_json.as_bytes())?;
            let rendered = code
                .render::<unicode::Dense1x2>()
                .dark_color(unicode::Dense1x2::Light)
                .light_color(unicode::Dense1x2::Dark)
                .build();
            println!("{rendered}");
            println!("Device:  {}", qr.device_name);
            println!("Expires: 120 seconds (single-use)");
            println!("Payload: {qr_json}");
        }
        IpcResponse::Devices { devices } => {
            if devices.is_empty() {
                println!("No paired devices.");
            } else {
                for d in devices {
                    let status = if d.revoked {
                        "revoked".into()
                    } else if d.connected {
                        format!("connected ({})", d.link_kind.as_deref().unwrap_or("unknown"))
                    } else {
                        "offline".into()
                    };
                    let batt = d
                        .battery
                        .map(|b| {
                            format!(
                                " batt={}%{}",
                                b.level,
                                if b.charging { "+" } else { "" }
                            )
                        })
                        .unwrap_or_default();
                    println!(
                        "{}  {:?}  {}  [{}]{}",
                        d.name, d.kind, d.endpoint_id, status, batt
                    );
                }
            }
        }
        IpcResponse::Pong {
            endpoint_id,
            device_name,
            rtt_ms,
            link_kind,
        } => {
            println!("pong from {device_name} ({endpoint_id}): rtt={rtt_ms}ms via {link_kind}");
        }
        IpcResponse::Transfers { transfers } => {
            if transfers.is_empty() {
                println!("No transfers.");
            } else {
                for t in transfers {
                    println!(
                        "{}  {}  {}  {}/{}  [{}]",
                        t.transfer_id, t.direction, t.file_name, t.bytes_done, t.total_bytes, t.state
                    );
                }
            }
        }
        IpcResponse::Notifications { notifications } => {
            println!("{} active notification(s)", notifications.len());
        }
        IpcResponse::Activity { items } => {
            for item in items {
                println!("[{}] {}", item.kind, item.summary);
            }
        }
        IpcResponse::Media { phone, desktop } => {
            if let Some(p) = phone {
                println!(
                    "phone [{}]: {} - {} ({})",
                    p.player_name,
                    p.title,
                    p.artist,
                    if p.playing { "Playing" } else { "Paused" }
                );
            } else {
                println!("phone: no active media");
            }
            if let Some(d) = desktop {
                println!(
                    "desktop [{}]: {} - {} ({})",
                    d.player_name,
                    d.title,
                    d.artist,
                    if d.playing { "Playing" } else { "Paused" }
                );
            } else {
                println!("desktop: no active MPRIS player");
            }
        }
        IpcResponse::Ok { message } => println!("{message}"),
        IpcResponse::Commands { commands } => {
            for c in commands {
                println!("{:<18}  {}", c.id, c.label);
            }
        }
        IpcResponse::AndroidApps { apps } => {
            if apps.is_empty() {
                println!("No synced Android apps yet (enable screen_mirror and run `phonectl apps --sync`).");
            } else {
                for a in apps {
                    println!("{:<36}  {}", a.package_name, a.label);
                }
            }
        }
        IpcResponse::ScrcpySessions { sessions } => {
            if sessions.is_empty() {
                println!("No active scrcpy sessions.");
            } else {
                for s in sessions {
                    println!(
                        "{:<28}  {:?}  pid={}  class={}",
                        s.session_id,
                        s.kind,
                        s.pid,
                        s.window_class.as_deref().unwrap_or("-")
                    );
                }
            }
        }
        IpcResponse::V4l2Sinks {
            sinks,
            loopback_loaded,
            help,
        } => {
            println!("v4l2loopback loaded: {loopback_loaded}");
            for s in sinks {
                let tag = if s.is_loopback { "loopback" } else { "hardware" };
                println!("  {}  [{}]  {}", s.device_path, tag, s.label);
            }
            if let Some(h) = help {
                println!("\n{h}");
            }
        }
        IpcResponse::Error { message } => bail!("{message}"),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let sock = cli.socket.unwrap_or_else(default_socket_path);

    let req = match cli.command {
        Commands::Status => IpcRequest::Status,
        Commands::Pair => IpcRequest::PairStart,
        Commands::Devices | Commands::Battery => IpcRequest::ListDevices,
        Commands::Ping { endpoint_id } => IpcRequest::Ping { endpoint_id },
        Commands::Unpair { endpoint_id } => IpcRequest::Unpair { endpoint_id },
        Commands::Capability {
            endpoint_id,
            name,
            state,
        } => IpcRequest::SetCapability {
            endpoint_id,
            capability: name,
            enabled: state == "on",
        },
        Commands::Find { stop, endpoint_id } => IpcRequest::FindPhone {
            endpoint_id,
            active: !stop,
        },
        Commands::Send { path, endpoint_id } => {
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            IpcRequest::SendFile {
                endpoint_id,
                path: abs.display().to_string(),
            }
        }
        Commands::Transfers => IpcRequest::ListTransfers,
        Commands::Media {
            action,
            endpoint_id,
        } => {
            if action == "status" {
                IpcRequest::MediaStatus { endpoint_id }
            } else {
                IpcRequest::MediaCommand {
                    endpoint_id,
                    action,
                }
            }
        }
        Commands::Commands => IpcRequest::ListCommands,
        Commands::RunCommand { command_id } => IpcRequest::RunCommand {
            endpoint_id: None,
            command_id,
        },
        Commands::Clip { text, endpoint_id } => IpcRequest::SendClipboardText { endpoint_id, text },
        Commands::Apps { sync, endpoint_id } => {
            if sync {
                IpcRequest::SyncApps { endpoint_id }
            } else {
                IpcRequest::ListApps { endpoint_id }
            }
        }
        Commands::LaunchApp {
            package_name,
            endpoint_id,
        } => IpcRequest::LaunchApp {
            endpoint_id,
            package_name,
        },
        Commands::Mirror {
            no_keep_awake,
            endpoint_id,
        } => IpcRequest::StartMirror {
            endpoint_id,
            keep_awake: Some(!no_keep_awake),
        },
        Commands::Webcam {
            sink,
            facing,
            size,
            preview,
            sinks,
            endpoint_id,
        } => {
            if sinks {
                IpcRequest::ListV4l2Sinks
            } else {
                IpcRequest::StartWebcam {
                    endpoint_id,
                    v4l2_sink: sink,
                    facing,
                    camera_size: size,
                    preview_window: Some(preview),
                }
            }
        }
        Commands::Sessions => IpcRequest::ListScrcpySessions,
        Commands::StopMirror { session_id } => IpcRequest::StopScrcpy { session_id },
    };

    let resp = send_ipc(&sock, &req).await?;
    if cli.json {
        println!("{}", serde_json::to_string(&resp)?);
        if let IpcResponse::Error { message } = resp {
            bail!("{message}");
        }
        return Ok(());
    }
    render_human(resp)
}
