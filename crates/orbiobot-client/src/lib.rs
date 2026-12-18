//! Orbiobot Desktop API client.
//!
//! The desktop app holds one Ed25519 key per computer and signs every request
//! after pairing. One computer can have Fansly, OnlyFans, or both connections.

mod client;
mod identity;

pub use client::{
    ClaimResponse, ConnectionInfo, ConnectionStatus, DeviceClient, HeartbeatResponse,
    StatusResponse,
};
pub use identity::{
    DeviceIdentity, PUBLIC_KEY_BYTES, SIGNATURE_BYTES, new_nonce, signature_payload,
    verify_signature,
};

pub use orbiobot_platform::sync::{
    Capabilities, CreatorIdentity, SYNC_SCHEMA_VERSION, SnapshotSubscription, SnapshotTier,
    SyncRequest, SyncResponse,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("network error: {0}")]
    Transport(String),
    #[error("Orbiobot returned {status}: {code} {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("invalid response: {0}")]
    Decode(String),
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("device is not paired yet")]
    NotPaired,
    #[error("signing failed")]
    Signing,
}
