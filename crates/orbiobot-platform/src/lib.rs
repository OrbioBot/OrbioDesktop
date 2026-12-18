//! Platform clients and sync types for Orbiobot Desktop.
//!
//! The desktop port intentionally mirrors the normalization rules used by the
//! Go bot. The fixtures in `../../fixtures` are the cross-language contract.

pub mod errors;
pub mod fansly;
pub mod onlyfans;
pub mod sync;
pub mod types;

pub use errors::PlatformError;
pub use types::{Account, ClaimedSession, Platform, Subscription, SubscriptionStatus, Tier};
