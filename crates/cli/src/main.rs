//! `phonectl` — CLI and JSON IPC client for `phoned`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use phonebridge_core::ipc::{CallAudioTargetChoice, IpcRequest, IpcResponse};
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
    /// Show Bluetooth HFP telephony and active call status
    Calls,
    /// Dial a phone number over Bluetooth HFP
    Dial {
        number: String,
        endpoint_id: Option<String>,
    },
    /// Answer an incoming call over Bluetooth HFP
    Answer {
        call_path: Option<String>,
        endpoint_id: Option<String>,
    },
    /// Hang up an active/ringing call (or all calls)
    Hangup {
        call_path: Option<String>,
        endpoint_id: Option<String>,
    },
    /// Send DTMF tones during an active call
    Dtmf {
        tones: String,
        endpoint_id: Option<String>,
    },
    /// Switch call audio between laptop (PipeWire HFP) and phone
    CallAudio {
        #[arg(value_parser = ["laptop", "phone"])]
        target: String,
        endpoint_id: Option<String>,
    },
    /// Switch phone media audio (Bluetooth A2DP) between phone speakers and laptop speakers
    MediaAudio {
        #[arg(value_parser = ["laptop", "phone"])]
        target: String,
        endpoint_id: Option<String>,
    },
    /// List or sync phone contacts used for caller ID & SMS
    Contacts {
        #[arg(long)]
        sync: bool,
        endpoint_id: Option<String>,
    },
    /// View SMS threads/messages or send a standard SMS (RCS uses notification inline-reply)
    Sms {
        #[arg(long)]
        thread: Option<i64>,
        #[arg(long)]
        refresh: bool,
        #[arg(long)]
        send_to: Option<String>,
        #[arg(long)]
        body: Option<String>,
        endpoint_id: Option<String>,
    },
    /// Run system health diagnostics across PipeWire, BlueZ, Wayland, Notifications, and scrcpy
    Doctor,
    /// Mount the phone's sync folder at ~/PhoneBridge (FUSE)
    Mount,
    /// Unmount the phone folder
    Unmount,
    /// Trigger a folder sync cycle now
    SyncNow,
    /// Show folder sync + mount status
    SyncStatus,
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
        IpcResponse::TelephonyStatus { snapshot } => {
            println!(
                "media:    target={:?} (bt_connected={}, a2dp_laptop={})",
                snapshot.media_audio_target, snapshot.bluetooth_connected, snapshot.a2dp_connected
            );
            println!(
                "gateway:  {}",
                snapshot.gateway_path.as_deref().unwrap_or("none")
            );
            println!(
                "sco:      {} (call_target={:?}, reject_sco={:?})",
                snapshot.sco_state.as_deref().unwrap_or("n/a"),
                snapshot.audio_target,
                snapshot.reject_sco
            );
            if snapshot.calls.is_empty() {
                println!("calls:    none");
            } else {
                for c in snapshot.calls {
                    let who = c.contact_name.unwrap_or_else(|| c.phone_number.clone());
                    println!("call:     {} [{}] ({}) {}", who, c.state, c.phone_number, c.call_path);
                }
            }
        }
        IpcResponse::Contacts { contacts } => {
            if contacts.is_empty() {
                println!("No synced contacts yet (enable calls/sms and run `phonectl contacts --sync`).");
            } else {
                for c in contacts {
                    println!("{}  <{}>", c.display_name, c.phone_number);
                }
            }
        }
        IpcResponse::SmsThreads { threads } => {
            if threads.is_empty() {
                println!("No SMS threads cached (enable sms and run `phonectl sms --refresh`).");
            } else {
                for t in threads {
                    let name = if t.contact_name.is_empty() {
                        t.address.as_str()
                    } else {
                        t.contact_name.as_str()
                    };
                    println!(
                        "#{:<5}  {:<22}  (unread={})  {}",
                        t.thread_id, name, t.unread_count, t.snippet
                    );
                }
            }
        }
        IpcResponse::SmsMessages { thread_id, messages } => {
            println!("Thread #{thread_id} ({} message(s)):", messages.len());
            for m in messages {
                let dir = if m.outgoing { "You" } else { m.address.as_str() };
                println!("  [{dir}] {}", m.body);
            }
        }
        IpcResponse::SyncStatus { status } => {
            println!("Mounted: {} ({})", status.mounted, status.mountpoint);
            println!("Last sync: {}", status.last_sync_unix_ms);
            println!("Camera files backed up: {}", status.camera_files_backed_up);
            if let Some(err) = &status.last_error {
                println!("Last error: {err}");
            }
        }
        IpcResponse::Doctor { checks, summary } => {
            println!("PhoneBridge Doctor — {summary}\n");
            for c in checks {
                let icon = match c.status.as_str() {
                    "ok" => "OK  ",
                    "warn" => "WARN",
                    _ => "FAIL",
                };
                println!("[{icon}] {:<24}  {}", c.name, c.detail);
                if let Some(h) = c.hint {
                    println!("       hint: {h}");
                }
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
        Commands::Calls => IpcRequest::TelephonyStatus,
        Commands::Dial {
            number,
            endpoint_id,
        } => IpcRequest::DialCall {
            endpoint_id,
            number,
        },
        Commands::Answer {
            call_path,
            endpoint_id,
        } => IpcRequest::AnswerCall {
            endpoint_id,
            call_path,
        },
        Commands::Hangup {
            call_path,
            endpoint_id,
        } => IpcRequest::HangupCall {
            endpoint_id,
            call_path,
        },
        Commands::Dtmf { tones, endpoint_id } => IpcRequest::SendDtmf { endpoint_id, tones },
        Commands::CallAudio {
            target,
            endpoint_id,
        } => IpcRequest::SetCallAudioTarget {
            endpoint_id,
            target: if target == "phone" {
                CallAudioTargetChoice::Phone
            } else {
                CallAudioTargetChoice::Laptop
            },
        },
        Commands::MediaAudio {
            target,
            endpoint_id,
        } => IpcRequest::SetMediaAudioTarget {
            endpoint_id,
            target: if target == "phone" {
                CallAudioTargetChoice::Phone
            } else {
                CallAudioTargetChoice::Laptop
            },
        },
        Commands::Contacts { sync, endpoint_id } => {
            if sync {
                IpcRequest::SyncContacts { endpoint_id }
            } else {
                IpcRequest::ListContacts { endpoint_id }
            }
        }
        Commands::Sms {
            thread,
            refresh,
            send_to,
            body,
            endpoint_id,
        } => match (send_to, body) {
            (Some(address), Some(text)) => IpcRequest::SendSms {
                endpoint_id,
                address,
                body: text,
            },
            (Some(_), None) | (None, Some(_)) => {
                bail!("pass both --send-to <NUMBER> and --body <TEXT>");
            }
            (None, None) => {
                if let Some(tid) = thread {
                    IpcRequest::ListSmsMessages {
                        endpoint_id,
                        thread_id: tid,
                        refresh: Some(refresh),
                    }
                } else {
                    IpcRequest::ListSmsThreads {
                        endpoint_id,
                        refresh: Some(refresh),
                    }
                }
            }
        },
        Commands::Doctor => IpcRequest::Doctor,
        Commands::Mount => IpcRequest::MountPhone,
        Commands::Unmount => IpcRequest::UnmountPhone,
        Commands::SyncNow => IpcRequest::SyncNow,
        Commands::SyncStatus => IpcRequest::SyncStatus,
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
