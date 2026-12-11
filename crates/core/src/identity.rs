//! Per-device Ed25519 identity and X25519 Noise key material.
//!
//! Secret bytes are zeroized on drop and redacted from `Debug` output.

use std::fmt;

use iroh::{EndpointId, SecretKey};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Persistent cryptographic identity for a single PhoneBridge device.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct DeviceIdentity {
    ed25519_secret: [u8; 32],
    x25519_secret: [u8; 32],
}

impl fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceIdentity")
            .field("endpoint_id", &self.endpoint_id().fmt_short().to_string())
            .field("ed25519_secret", &"[REDACTED]")
            .field("x25519_secret", &"[REDACTED]")
            .finish()
    }
}

impl DeviceIdentity {
    /// Generates a fresh Ed25519 + X25519 identity pair.
    pub fn generate() -> Self {
        let ed = SecretKey::generate();
        let x25519_secret: [u8; 32] = rand::random();
        Self {
            ed25519_secret: ed.to_bytes(),
            x25519_secret,
        }
    }

    /// Reconstructs an identity from stored 32-byte Ed25519 and X25519 secrets.
    pub fn from_secrets(ed25519_secret: [u8; 32], x25519_secret: [u8; 32]) -> Self {
        Self {
            ed25519_secret,
            x25519_secret,
        }
    }

    /// Serializes both 32-byte secrets into a 64-byte blob for secure storage (Secret Service / Keystore).
    pub fn to_secret_blob(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        out[..32].copy_from_slice(&self.ed25519_secret);
        out[32..].copy_from_slice(&self.x25519_secret);
        out
    }

    /// Restores an identity from a 64-byte secret blob.
    pub fn from_secret_blob(blob: &[u8]) -> Result<Self, &'static str> {
        if blob.len() != 64 {
            return Err("device identity secret blob must be 64 bytes");
        }
        let mut ed = [0u8; 32];
        let mut x = [0u8; 32];
        ed.copy_from_slice(&blob[..32]);
        x.copy_from_slice(&blob[32..]);
        Ok(Self {
            ed25519_secret: ed,
            x25519_secret: x,
        })
    }

    /// Returns the iroh Ed25519 [`SecretKey`].
    pub fn iroh_secret_key(&self) -> SecretKey {
        SecretKey::from_bytes(&self.ed25519_secret)
    }

    /// Returns the public iroh [`EndpointId`] (Ed25519 public key).
    pub fn endpoint_id(&self) -> EndpointId {
        self.iroh_secret_key().public()
    }

    /// Returns the 32-byte X25519 public key shared during pairing for Phase 7 Noise_IK.
    pub fn x25519_public(&self) -> [u8; 32] {
        let secret = x25519_dalek::StaticSecret::from(self.x25519_secret);
        let pub_key = x25519_dalek::PublicKey::from(&secret);
        pub_key.to_bytes()
    }

    /// Returns a copy of the X25519 static secret bytes (caller should zeroize).
    pub fn x25519_secret(&self) -> [u8; 32] {
        self.x25519_secret
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_secret_blob_and_redact_debug() {
        let id = DeviceIdentity::generate();
        let blob = id.to_secret_blob();
        let restored = DeviceIdentity::from_secret_blob(&blob).unwrap();
        assert_eq!(id.endpoint_id(), restored.endpoint_id());
        assert_eq!(id.x25519_public(), restored.x25519_public());

        let dbg = format!("{id:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&hex::encode(id.x25519_secret())));
    }
}

