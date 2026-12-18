//! Types for the versioned desktop sync contract.
//!
//! These mirror `contracts/desktop-sync-v1.json` and
//! `contracts/desktop-sync-response-v1.json`.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::types::{Account, Platform, Subscription, Tier};

pub const SYNC_SCHEMA_VERSION: u32 = 1;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Create a lowercase-free ULID for one snapshot. 48 bits of milliseconds and
/// 80 bits of randomness, encoded as 26 Crockford base32 characters.
pub fn new_snapshot_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
        & ((1u128 << 48) - 1);
    let random = rand::random::<u128>() & ((1u128 << 80) - 1);
    let mut value = (millis << 80) | random;
    let mut chars = [b'0'; 26];
    for index in (0..26).rev() {
        chars[index] = CROCKFORD[(value & 31) as usize];
        value >>= 5;
    }
    String::from_utf8(chars.to_vec()).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRequest {
    pub schema: u32,
    pub snapshot_id: String,
    pub platform: Platform,
    pub observed_at: i64,
    pub creator: CreatorIdentity,
    pub capabilities: Capabilities,
    pub follows: Vec<String>,
    pub subscriptions: Vec<SnapshotSubscription>,
    pub tiers: Vec<SnapshotTier>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatorIdentity {
    pub platform_user_id: String,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

impl From<&Account> for CreatorIdentity {
    fn from(account: &Account) -> Self {
        Self {
            platform_user_id: account.platform_user_id.clone(),
            username: account.username.clone(),
            display_name: Some(account.display_name.clone()).filter(|name| !name.is_empty()),
            avatar_url: account.avatar_url.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub followers: bool,
    pub subscribers: bool,
    pub tiers: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotSubscription {
    pub fan_platform_id: String,
    pub status: crate::types::SubscriptionStatus,
    pub ends_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_tier_id: Option<String>,
}

impl From<Subscription> for SnapshotSubscription {
    fn from(subscription: Subscription) -> Self {
        Self {
            fan_platform_id: subscription.fan_platform_id,
            status: subscription.status,
            ends_at: subscription.ends_at,
            platform_tier_id: subscription.platform_tier_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotTier {
    pub platform_tier_id: String,
    pub name: String,
    pub price_cents: i64,
    pub is_active: bool,
}

impl From<Tier> for SnapshotTier {
    fn from(tier: Tier) -> Self {
        Self {
            platform_tier_id: tier.platform_tier_id,
            name: tier.name,
            price_cents: tier.price_cents,
            is_active: tier.is_active,
        }
    }
}

impl SyncRequest {
    pub fn new(
        snapshot_id: impl Into<String>,
        account: &Account,
        capabilities: Capabilities,
        observed_at: i64,
        follows: Vec<String>,
        subscriptions: Vec<Subscription>,
        tiers: Vec<Tier>,
    ) -> Self {
        Self {
            schema: SYNC_SCHEMA_VERSION,
            snapshot_id: snapshot_id.into(),
            platform: account.platform,
            observed_at,
            creator: CreatorIdentity::from(account),
            capabilities,
            follows,
            subscriptions: subscriptions.into_iter().map(Into::into).collect(),
            tiers: tiers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncResponse {
    pub accepted: bool,
    pub snapshot_id: String,
    pub follows: i64,
    pub subscriptions: i64,
    pub tiers: i64,
    pub server_time: i64,
    pub next_sync_after: i64,
    pub role_sync_queued: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_id_is_a_ulid() {
        let id = new_snapshot_id();
        assert_eq!(id.len(), 26);
        assert!(id.bytes().all(|byte| CROCKFORD.contains(&byte)));
        let second = new_snapshot_id();
        assert_ne!(id, second);
    }
}
