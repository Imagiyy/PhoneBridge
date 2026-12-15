//! Shared protocol, identity, pairing, and transport abstractions for PhoneBridge.

pub mod clipboard;
pub mod commands;
pub mod identity;
pub mod ipc;
pub mod iroh_link;
pub mod link;
pub mod noise_link;
pub mod pairing;
pub mod proto;
pub mod sanitize;
pub mod transfer;

pub use identity::DeviceIdentity;
pub use iroh_link::{IrohLink, IrohNode, PHONEBRIDGE_ALPN};
pub use link::{Link, LinkError, LinkKind, PeerTrustStore};
pub use noise_link::NoiseLink;
pub use pairing::{
    Capabilities, DeviceKind, PairedDevice, PairingOffer, PairingSession, QrPayload,
    PAIRING_TOKEN_TTL_SECS,
};
pub use proto::{
    decode_envelope, encode_envelope, read_framed_envelope, write_framed_envelope, Envelope,
    MAX_FRAME_BYTES, MAX_PAIRING_FRAME_BYTES, PROTOCOL_VERSION,
};

