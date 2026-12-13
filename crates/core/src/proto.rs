//! Protobuf message types and length-prefixed framing with strict frame caps.

use prost::Message;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::link::LinkError;

pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/phonebridge.v1.rs"));
}

pub use pb::{
    envelope::Body, AndroidAppEntry, AndroidAppList, AndroidAppListRequest, AudioRoutingSetRequest,
    AudioRoutingState, AudioStreamKind, BatteryStatus, CallAudioRouteRequest, CallAudioTarget,
    ClipboardUpdate, ContactEntry, ContactList, ContactListRequest, DeviceKind, Envelope,
    Error as ProtoError, FileAccept, FileChunk, FileDone, FileOffer, FindPhone, FsEntry,
    FsListRequest, FsListResponse, FsManifest, FsManifestRequest, FsMutateKind, FsMutateRequest,
    FsMutateResponse, FsPullRequest, FsReadRequest, FsReadResponse, FsRoot, FsStatRequest,
    FsStatResponse, FsWriteRequest, FsWriteResponse, KeyEvent, KeyEventKind, MediaCommand,
    MediaState, NotificationDismiss,
    NotificationPost, NotificationReply, PairRequest, PairResponse, Ping, PointerEvent,
    PointerEventKind, Pong, RemoteCommandExec, RemoteCommandList, RemoteCommandResult,
    RemoteCommandSpec, SmsMessageItem, SmsMessagesRequest, SmsMessagesResponse, SmsSendRequest,
    SmsSendResult, SmsThreadSummary, SmsThreadsRequest, SmsThreadsResponse, SyncChanged,
    SyncEntry,
};

/// Wire protocol version for Phase 1+.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum serialized protobuf envelope size (16 MiB).
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Tighter frame cap for unauthenticated pairing handshakes (64 KiB).
pub const MAX_PAIRING_FRAME_BYTES: usize = 64 * 1024;

/// Encodes an [`Envelope`] with a 4-byte big-endian length prefix.
pub fn encode_envelope(env: &Envelope, max_bytes: usize) -> Result<Vec<u8>, LinkError> {
    let payload_len = env.encoded_len();
    if payload_len > max_bytes {
        return Err(LinkError::FrameTooLarge {
            size: payload_len,
            max: max_bytes,
        });
    }
    let mut out = Vec::with_capacity(4 + payload_len);
    out.extend_from_slice(&(payload_len as u32).to_be_bytes());
    env.encode(&mut out)
        .map_err(|e| LinkError::Codec(e.to_string()))?;
    Ok(out)
}

/// Decodes an [`Envelope`] from raw protobuf payload bytes (without length prefix).
pub fn decode_envelope(payload: &[u8], max_bytes: usize) -> Result<Envelope, LinkError> {
    if payload.len() > max_bytes {
        return Err(LinkError::FrameTooLarge {
            size: payload.len(),
            max: max_bytes,
        });
    }
    let env = Envelope::decode(payload).map_err(|e| LinkError::Codec(e.to_string()))?;
    if env.version != PROTOCOL_VERSION {
        return Err(LinkError::UnsupportedVersion(env.version));
    }
    Ok(env)
}

/// Writes a length-prefixed [`Envelope`] to an async writer.
pub async fn write_framed_envelope<W: AsyncWrite + Unpin>(
    writer: &mut W,
    env: &Envelope,
    max_bytes: usize,
) -> Result<(), LinkError> {
    let frame = encode_envelope(env, max_bytes)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads and decodes a length-prefixed [`Envelope`] from an async reader.
pub async fn read_framed_envelope<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Envelope, LinkError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > max_bytes {
        return Err(LinkError::FrameTooLarge {
            size: len,
            max: max_bytes,
        });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    decode_envelope(&payload, max_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trip_ping_envelope() {
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id: 42,
            reply_to: 0,
            body: Some(Body::Ping(Ping {
                timestamp_ms: 1_700_000_000_000,
            })),
        };
        let mut buf = Vec::new();
        write_framed_envelope(&mut buf, &env, MAX_FRAME_BYTES)
            .await
            .unwrap();
        let mut cursor = std::io::Cursor::new(buf);
        let decoded = read_framed_envelope(&mut cursor, MAX_FRAME_BYTES)
            .await
            .unwrap();
        assert_eq!(decoded, env);
    }

    #[tokio::test]
    async fn rejects_oversized_frame_before_allocating() {
        let fake_len = ((MAX_PAIRING_FRAME_BYTES + 1) as u32).to_be_bytes();
        let mut cursor = std::io::Cursor::new(fake_len.to_vec());
        let err = read_framed_envelope(&mut cursor, MAX_PAIRING_FRAME_BYTES)
            .await
            .unwrap_err();
        assert!(matches!(err, LinkError::FrameTooLarge { .. }));
    }

    #[tokio::test]
    async fn rejects_unsupported_protocol_version() {
        let env = Envelope {
            version: 99,
            id: 1,
            reply_to: 0,
            body: Some(Body::Ping(Ping { timestamp_ms: 0 })),
        };
        let encoded = encode_envelope(&env, MAX_FRAME_BYTES).unwrap();
        let mut cursor = std::io::Cursor::new(encoded);
        let err = read_framed_envelope(&mut cursor, MAX_FRAME_BYTES)
            .await
            .unwrap_err();
        assert!(matches!(err, LinkError::UnsupportedVersion(99)));
    }

    #[tokio::test]
    async fn round_trip_android_app_list_envelope() {
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id: 77,
            reply_to: 0,
            body: Some(Body::AndroidAppList(AndroidAppList {
                apps: vec![AndroidAppEntry {
                    package_name: "com.android.settings".into(),
                    label: "Settings".into(),
                    icon_png: b"\x89PNG\r\n\x1a\nabc".to_vec(),
                }],
                clear_existing: true,
                has_more: false,
            })),
        };
        let mut buf = Vec::new();
        write_framed_envelope(&mut buf, &env, MAX_FRAME_BYTES)
            .await
            .unwrap();
        let mut cursor = std::io::Cursor::new(buf);
        let decoded = read_framed_envelope(&mut cursor, MAX_FRAME_BYTES)
            .await
            .unwrap();
        assert_eq!(decoded, env);
    }

    #[tokio::test]
    async fn round_trip_sms_threads_envelope() {
        let env = Envelope {
            version: PROTOCOL_VERSION,
            id: 88,
            reply_to: 12,
            body: Some(Body::SmsThreadsResponse(SmsThreadsResponse {
                threads: vec![SmsThreadSummary {
                    thread_id: 5,
                    address: "+15550100".into(),
                    contact_name: "Alice".into(),
                    snippet: "hello".into(),
                    date_ms: 1_700_000_000_000,
                    unread_count: 1,
                }],
            })),
        };
        let mut buf = Vec::new();
        write_framed_envelope(&mut buf, &env, MAX_FRAME_BYTES)
            .await
            .unwrap();
        let mut cursor = std::io::Cursor::new(buf);
        let decoded = read_framed_envelope(&mut cursor, MAX_FRAME_BYTES)
            .await
            .unwrap();
        assert_eq!(decoded, env);
    }
}

