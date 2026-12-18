//! OnlyFans response parsing and subscriber normalization.

pub mod client;
pub mod sign;

pub use client::{OnlyFansClient, OnlyFansSession};

use std::collections::HashSet;

use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::errors::PlatformError;
use crate::types::{Account, Platform, Subscription, SubscriptionStatus};

/// One page of `/api2/v2/subscriptions/subscribers`.
#[derive(Debug, Clone, Deserialize)]
pub struct SubscribersPage {
    #[serde(default)]
    pub list: Vec<SubscriberEntry>,
    #[serde(default, rename = "hasMore")]
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubscriberEntry {
    pub id: i64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "subscribedOn")]
    pub subscribed_on: bool,
    #[serde(default, rename = "subscribedOnData")]
    pub subscribed_on_data: Option<SubBlock>,
    #[serde(default, rename = "subscribedByData")]
    pub subscribed_by_data: Option<SubBlock>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SubBlock {
    #[serde(default)]
    pub price: f64,
    #[serde(default, rename = "expiredAt")]
    pub expired_at: String,
    #[serde(default)]
    pub subscribes: Vec<Subscribe>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Subscribe {
    #[serde(default, rename = "subscriberId")]
    pub subscriber_id: i64,
    #[serde(default, rename = "userId")]
    pub user_id: i64,
    #[serde(default)]
    pub price: f64,
}

/// The normalized fan lists from one or more subscriber pages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedFans {
    pub follows: Vec<String>,
    pub subscriptions: Vec<Subscription>,
}

/// Parse `/api2/v2/users/me`.
pub fn parse_me(body: &[u8]) -> Result<Account, PlatformError> {
    #[derive(Deserialize)]
    struct Me {
        id: i64,
        #[serde(default)]
        username: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        avatar: Option<String>,
        #[serde(default, rename = "isPerformer")]
        is_performer: bool,
        #[serde(default, rename = "isRealPerformer")]
        is_real_performer: bool,
        #[serde(default, rename = "isPrivateRestriction")]
        is_private_restriction: bool,
    }

    let me: Me = serde_json::from_slice(body)
        .map_err(|error| PlatformError::parse("onlyfans account", error))?;
    if !me.is_performer && !me.is_real_performer {
        return Err(PlatformError::NotCreator);
    }
    let username = if me.username.is_empty() {
        me.id.to_string()
    } else {
        me.username
    };
    let display_name = me.name.unwrap_or_else(|| username.clone());
    Ok(Account {
        platform: Platform::OnlyFans,
        platform_user_id: me.id.to_string(),
        username,
        display_name,
        avatar_url: me.avatar,
        live_only: me.is_private_restriction,
    })
}

/// Parse one subscriber page.
pub fn parse_subscribers_page(body: &[u8]) -> Result<SubscribersPage, PlatformError> {
    serde_json::from_slice(body)
        .map_err(|error| PlatformError::parse("onlyfans subscribers", error))
}

/// Pick the block that represents the listed fan's subscription to the
/// requesting creator. The direction is confirmed by matching subscriberId
/// and userId inside `subscribes`, mirroring the Go collector.
fn pick_block(entry: &SubscriberEntry, my_id: i64) -> Option<&SubBlock> {
    let matches = |block: &SubBlock| {
        block
            .subscribes
            .iter()
            .any(|sub| sub.subscriber_id == entry.id && sub.user_id == my_id)
    };

    if let Some(block) = entry.subscribed_on_data.as_ref()
        && matches(block)
    {
        return Some(block);
    }
    if let Some(block) = entry.subscribed_by_data.as_ref()
        && matches(block)
    {
        return Some(block);
    }
    entry.subscribed_on_data.as_ref()
}

fn parse_time(value: &str) -> Option<i64> {
    if value.is_empty() {
        return None;
    }
    OffsetDateTime::parse(value, &Rfc3339)
        .ok()
        .map(|time| time.unix_timestamp())
}

/// Normalize subscriber pages into follows and paid subscriptions.
///
/// Every fan with `subscribedOn = true` becomes a follow. If the subscription
/// block has a positive price, it also becomes an active subscription with the
/// `paid` tier and the block's expiry. Free followers are follows only.
pub fn normalize(pages: &[SubscribersPage], my_id: i64) -> NormalizedFans {
    let mut seen = HashSet::new();
    let mut follows = Vec::new();
    let mut subscriptions = Vec::new();

    for page in pages {
        for entry in &page.list {
            if !entry.subscribed_on || !seen.insert(entry.id) {
                continue;
            }
            let fan_id = entry.id.to_string();
            follows.push(fan_id.clone());

            let Some(block) = pick_block(entry, my_id) else {
                continue;
            };
            if block.price <= 0.0 {
                continue;
            }
            subscriptions.push(Subscription {
                fan_platform_id: fan_id,
                status: SubscriptionStatus::Active,
                ends_at: parse_time(&block.expired_at).unwrap_or(0),
                platform_tier_id: Some("paid".to_string()),
            });
        }
    }

    NormalizedFans {
        follows,
        subscriptions,
    }
}
