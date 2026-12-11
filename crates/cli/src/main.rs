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
    /// List paired devices
    Devices,
    /// Ping a paired device over the active Link
    Ping {
        /// Optional peer endpoint ID (defaults to the sole active paired device)
        endpoint_id: Option<String>,
    },
    /// Revoke/unpair a device across every transport
    Unpair { endpoint_id: String },
    /// Enable or disable a per-device capability flag
    Capability {
        endpoint_id: String,
        name: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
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
        IpcResponse::PairOffer { qr, qr_json } => {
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
                    println!("{}  {:?}  {}  [{}]", d.name, d.kind, d.endpoint_id, status);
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
        IpcResponse::Ok { message } => println!("{message}"),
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
        Commands::Devices => IpcRequest::ListDevices,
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
