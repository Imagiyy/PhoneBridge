//! JSON-line IPC protocol shared between `phoned`, `phonectl`, and the desktop GUI.

use serde::{Deserialize, Serialize};

use crate::{
    apps::{AndroidAppSummary, ScrcpySessionSummary, V4l2SinkInfo},
    pairing::{Capabilities, QrPayload, StoredDeviceKind},
    transfer::TransferStatus,
};

/// Request sent from `phonectl` or the desktop GUI to `phoned` over the Unix socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    Status,
    PairStart,
    ListDevices,
    Ping {
        endpoint_id: Option<String>,
    },
    Unpair {
        endpoint_id: String,
    },
    SetCapability {
        endpoint_id: String,
        capability: String,
        enabled: bool,
    },
    FindPhone {
        endpoint_id: Option<String>,
        active: bool,
    },
    SendFile {
        endpoint_id: Option<String>,
        path: String,
    },
    ListTransfers,
    ListNotifications,
    ReplyNotification {
        endpoint_id: String,
        notif_id: String,
        reply_text: String,
    },
    DismissNotification {
        endpoint_id: String,
        notif_id: String,
    },
    ClearNotifications,
    ListActivity,
    MediaStatus {
        endpoint_id: Option<String>,
    },
    MediaCommand {
        endpoint_id: Option<String>,
        action: String,
    },
    SendClipboardText {
        endpoint_id: Option<String>,
        text: String,
    },
    ListCommands,
    RunCommand {
        endpoint_id: Option<String>,
        command_id: String,
    },
    ListApps {
        endpoint_id: Option<String>,
    },
    SyncApps {
        endpoint_id: Option<String>,
    },
    LaunchApp {
        endpoint_id: Option<String>,
        package_name: String,
    },
    StartMirror {
        endpoint_id: Option<String>,
        keep_awake: Option<bool>,
    },
    StartWebcam {
        endpoint_id: Option<String>,
        v4l2_sink: Option<String>,
        facing: Option<String>,
        camera_size: Option<String>,
        preview_window: Option<bool>,
    },
    StopScrcpy {
        session_id: Option<String>,
    },
    ListScrcpySessions,
    ListV4l2Sinks,
    TelephonyStatus,
    DialCall {
        endpoint_id: Option<String>,
        number: String,
    },
    AnswerCall {
        endpoint_id: Option<String>,
        call_path: Option<String>,
    },
    HangupCall {
        endpoint_id: Option<String>,
        call_path: Option<String>,
    },
    SendDtmf {
        endpoint_id: Option<String>,
        tones: String,
    },
    SetCallAudioTarget {
        endpoint_id: Option<String>,
        target: CallAudioTargetChoice,
    },
    SetMediaAudioTarget {
        endpoint_id: Option<String>,
        target: CallAudioTargetChoice,
    },
    ListContacts {
        endpoint_id: Option<String>,
    },
    SyncContacts {
        endpoint_id: Option<String>,
    },
    ListSmsThreads {
        endpoint_id: Option<String>,
        refresh: Option<bool>,
    },
    ListSmsMessages {
        endpoint_id: Option<String>,
        thread_id: i64,
        refresh: Option<bool>,
    },
    SendSms {
        endpoint_id: Option<String>,
        address: String,
        body: String,
    },
    Doctor,
    MountPhone,
    UnmountPhone,
    SyncNow,
    SyncStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallAudioTargetChoice {
    Laptop,
    #[default]
    Phone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveCallInfo {
    pub call_path: String,
    pub gateway_path: String,
    pub phone_number: String,
    pub contact_name: Option<String>,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelephonySnapshot {
    pub gateway_path: Option<String>,
    pub bluetooth_address: Option<String>,
    pub sco_state: Option<String>,
    pub reject_sco: Option<bool>,
    pub audio_target: CallAudioTargetChoice,
    #[serde(default)]
    pub media_audio_target: CallAudioTargetChoice,
    #[serde(default)]
    pub bluetooth_connected: bool,
    #[serde(default)]
    pub a2dp_connected: bool,
    pub calls: Vec<ActiveCallInfo>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactInfo {
    pub display_name: String,
    pub phone_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsThreadInfo {
    pub endpoint_id: String,
    pub thread_id: i64,
    pub address: String,
    pub contact_name: String,
    pub snippet: String,
    pub date_ms: i64,
    pub unread_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmsMessageInfo {
    pub id: i64,
    pub thread_id: i64,
    pub address: String,
    pub body: String,
    pub date_ms: i64,
    pub outgoing: bool,
    pub read: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub status: String,
    pub detail: String,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerBattery {
    pub level: u32,
    pub charging: bool,
    pub updated_at_unix_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationSummary {
    pub endpoint_id: String,
    pub notif_id: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub posted_at_ms: i64,
    pub can_reply: bool,
    pub is_ongoing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSummary {
    pub source: String,
    pub player_name: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub timestamp_ms: u64,
    pub kind: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncStatusInfo {
    pub mounted: bool,
    pub mountpoint: String,
    pub last_sync_unix_ms: u64,
    pub last_error: Option<String>,
    pub camera_files_backed_up: usize,
}

/// Device summary returned in IPC responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub endpoint_id: String,
    pub name: String,
    pub kind: StoredDeviceKind,
    pub revoked: bool,
    pub connected: bool,
    pub link_kind: Option<String>,
    #[serde(default)]
    pub last_rtt_ms: Option<u64>,
    #[serde(default)]
    pub last_seen_unix_ms: Option<u64>,
    pub battery: Option<PeerBattery>,
    pub capabilities: Capabilities,
}

/// Response returned from `phoned` to `phonectl` / desktop GUI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Status {
        endpoint_id: String,
        device_name: String,
        paired_count: usize,
        connected_count: usize,
    },
    PairOffer {
        qr: QrPayload,
        qr_json: String,
        /// Square boolean grid encoded as `'1'`/`'0'` rows so GUIs can render QR cleanly.
        qr_rows: Vec<String>,
    },
    Devices {
        devices: Vec<DeviceStatus>,
    },
    Pong {
        endpoint_id: String,
        device_name: String,
        rtt_ms: u64,
        link_kind: String,
    },
    Transfers {
        transfers: Vec<TransferStatus>,
    },
    Notifications {
        notifications: Vec<NotificationSummary>,
    },
    Activity {
        items: Vec<ActivityEntry>,
    },
    Media {
        phone: Option<MediaSummary>,
        desktop: Option<MediaSummary>,
    },
    Commands {
        commands: Vec<crate::commands::AllowlistedCommand>,
    },
    AndroidApps {
        apps: Vec<AndroidAppSummary>,
    },
    ScrcpySessions {
        sessions: Vec<ScrcpySessionSummary>,
    },
    V4l2Sinks {
        sinks: Vec<V4l2SinkInfo>,
        loopback_loaded: bool,
        help: Option<String>,
    },
    TelephonyStatus {
        snapshot: TelephonySnapshot,
    },
    Contacts {
        contacts: Vec<ContactInfo>,
    },
    SmsThreads {
        threads: Vec<SmsThreadInfo>,
    },
    SmsMessages {
        thread_id: i64,
        messages: Vec<SmsMessageInfo>,
    },
    Doctor {
        checks: Vec<DoctorCheck>,
        summary: String,
    },
    SyncStatus {
        status: SyncStatusInfo,
    },
    Ok {
        message: String,
    },
    Error {
        message: String,
    },
}
