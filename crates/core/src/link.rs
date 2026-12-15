//! Transport-agnostic Link trait and peer trust verification.

use async_trait::async_trait;
use iroh::EndpointId;
use thiserror::Error;

use crate::{pairing::PairedDevice, proto::Envelope};

/// Underlying transport kind for a live link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    IrohDirect,
    IrohRelay,
    UsbTcp,
    BluetoothRfcomm,
}

/// Errors returned by [`Link`] operations.
#[derive(Debug, Error)]
pub enum LinkError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame size {size} exceeds cap {max}")]
    FrameTooLarge { size: usize, max: usize },
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u32),
    #[error("protobuf codec error: {0}")]
    Codec(String),
    #[error("peer is not paired or has been revoked")]
    UntrustedPeer,
    #[error("link closed: {0}")]
    Closed(String),
    #[error("transport error: {0}")]
    Transport(String),
}

/// Trust store queried on every incoming/outgoing connection across every transport.
#[async_trait]
pub trait PeerTrustStore: Send + Sync {
    /// Returns true only when `peer` is paired and not revoked.
    async fn is_trusted(&self, peer: &EndpointId) -> bool;

    /// Returns the paired device record if `peer` is paired and not revoked.
    async fn get_trusted_device(&self, _peer: &EndpointId) -> Option<PairedDevice> {
        None
    }
}

/// Abstract bidirectional framed protobuf link (iroh, USB-TCP+Noise, or RFCOMM+Noise).
#[async_trait]
pub trait Link: Send + Sync {
    /// Current transport kind.
    fn kind(&self) -> LinkKind;

    /// Remote device's Ed25519 [`EndpointId`].
    fn remote_id(&self) -> EndpointId;

    /// Sends one framed protobuf [`Envelope`].
    async fn send_envelope(&self, env: &Envelope) -> Result<(), LinkError>;

    /// Receives the next framed protobuf [`Envelope`].
    async fn recv_envelope(&self) -> Result<Envelope, LinkError>;

    /// Returns true while the underlying connection has not been closed.
    fn is_alive(&self) -> bool;

    /// Returns the current round-trip time estimate in milliseconds, if known.
    fn rtt_ms(&self) -> Option<u64> {
        None
    }

    /// Gracefully closes the link.
    async fn close(&self, reason: &str);
}

