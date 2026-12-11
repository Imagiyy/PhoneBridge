//! JSON-line IPC protocol shared between `phoned` and `phonectl` (and Noctalia).

use serde::{Deserialize, Serialize};

use crate::pairing::{Capabilities, QrPayload, StoredDeviceKind};

/// Request sent from `phonectl` to `phoned` over the Unix domain socket.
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
    pub capabilities: Capabilities,
}

/// Response returned from `phoned` to `phonectl`.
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
    Ok {
        message: String,
    },
    Error {
        message: String,
    },
}

