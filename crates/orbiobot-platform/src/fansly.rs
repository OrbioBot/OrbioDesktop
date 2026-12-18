//! Fansly response parsing.
//!
//! These functions are pure: they turn bytes from the Fansly API into the
//! normalized types used by the sync contract. Network access lives in
//! `fansly::client`.

pub mod client;

pub use client::FanslyClient;

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use crate::errors::PlatformError;
use crate::types::{Account, ClaimedSession, Platform, Subscription, SubscriptionStatus, Tier};

fn decode<'a, T: Deserialize<'a>>(
    context: &'static str,
    body: &'a [u8],
) -> Result<T, PlatformError> {
    serde_json::from_slice(body).map_err(|error| PlatformError::parse(context, error))
}

fn value_string(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str()
        && !text.is_empty()
    {
        return Some(text.to_string());
    }
    value.as_i64().map(|number| number.to_string())
}

/// Parse `/api/v1/account/me`. Fansly returns the account either as the first
/// item of `response` or under `response.account`, depending on the session
/// type. Accept both shapes.
pub fn parse_account(body: &[u8]) -> Result<Account, PlatformError> {
    let envelope: Value = decode("fansly account", body)?;
    if !envelope
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PlatformError::Unsuccessful);
    }

    let response = envelope
        .get("response")
        .ok_or(PlatformError::Missing("response"))?;
    let account = if let Some(items) = response.as_array() {
        items.first().ok_or(PlatformError::Missing("response[0]"))?
    } else if let Some(account) = response.get("account") {
        account
    } else {
        response
    };

    let platform_user_id = account
        .get("id")
        .or_else(|| account.get("accountId"))
        .and_then(value_string)
        .ok_or(PlatformError::Missing("account.id"))?;
    let username = account
        .get("username")
        .and_then(value_string)
        .ok_or(PlatformError::Missing("account.username"))?;
    let display_name = account
        .get("displayName")
        .and_then(value_string)
        .unwrap_or_else(|| username.clone());
    let avatar_url = account
        .get("avatar")
        .and_then(|avatar| avatar.get("locations"))
        .and_then(Value::as_array)
        .and_then(|locations| locations.first())
        .and_then(|location| location.get("location"))
        .and_then(value_string);

    Ok(Account {
        platform: Platform::Fansly,
        platform_user_id,
        username,
        display_name,
        avatar_url,
        live_only: false,
    })
}

/// Parse a page of `/api/v1/account/{id}/followers`.
pub fn parse_followers(body: &[u8]) -> Result<Vec<String>, PlatformError> {
    let envelope: Value = decode("fansly followers", body)?;
    if !envelope
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PlatformError::Unsuccessful);
    }
    let items = envelope
        .get("response")
        .and_then(Value::as_array)
        .ok_or(PlatformError::Missing("response"))?;

    let mut seen = HashSet::new();
    let mut follows = Vec::new();
    for item in items {
        if let Some(id) = item.get("followerId").and_then(value_string)
            && seen.insert(id.clone())
        {
            follows.push(id);
        }
    }
    Ok(follows)
}

/// Parse a page of `/api/v1/subscribers`.
pub fn parse_subscribers(body: &[u8]) -> Result<Vec<Subscription>, PlatformError> {
    let envelope: Value = decode("fansly subscribers", body)?;
    if !envelope
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PlatformError::Unsuccessful);
    }
    let items = envelope
        .get("response")
        .and_then(|response| response.get("subscriptions"))
        .and_then(Value::as_array)
        .ok_or(PlatformError::Missing("response.subscriptions"))?;

    let mut seen = HashSet::new();
    let mut subscriptions = Vec::new();
    for item in items {
        let Some(fan_id) = item.get("subscriberId").and_then(value_string) else {
            continue;
        };
        if !seen.insert(fan_id.clone()) {
            continue;
        }

        let mut ends_at = item.get("endsAt").and_then(Value::as_i64).unwrap_or(0);
        if ends_at > 1_000_000_000_000 {
            ends_at /= 1000;
        }

        let status = match item.get("status").and_then(Value::as_i64) {
            Some(3) => SubscriptionStatus::Active,
            Some(4) => SubscriptionStatus::Lapsed,
            _ => SubscriptionStatus::Expired,
        };

        let tier = item
            .get("subscriptionTierId")
            .and_then(value_string)
            .filter(|value| !value.is_empty());

        subscriptions.push(Subscription {
            fan_platform_id: fan_id,
            status,
            ends_at,
            platform_tier_id: tier,
        });
    }
    Ok(subscriptions)
}

/// Parse the subscription tier catalog from `/api/v1/account?ids=...`.
pub fn parse_tiers(body: &[u8]) -> Result<Vec<Tier>, PlatformError> {
    let envelope: Value = decode("fansly tiers", body)?;
    if !envelope
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PlatformError::Unsuccessful);
    }
    let response = envelope
        .get("response")
        .and_then(Value::as_array)
        .ok_or(PlatformError::Missing("response"))?;
    let Some(account) = response.first() else {
        return Ok(Vec::new());
    };
    let tiers = account
        .get("subscriptionTiers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut out = Vec::new();
    for tier in tiers {
        let Some(id) = tier.get("id").and_then(value_string) else {
            continue;
        };
        let name = tier.get("name").and_then(value_string).unwrap_or_default();
        let price_cents = tier
            .get("price")
            .and_then(|price| {
                price
                    .as_i64()
                    .or_else(|| price.as_f64().map(|value| value as i64))
            })
            .unwrap_or(0);
        let is_active = tier
            .get("isActive")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        out.push(Tier {
            platform_tier_id: id,
            name,
            price_cents,
            is_active,
        });
    }
    Ok(out)
}

/// Parse the response from the one-time Management Session claim endpoint.
pub fn parse_claim(body: &[u8]) -> Result<ClaimedSession, PlatformError> {
    let envelope: Value = decode("fansly claim", body)?;
    if !envelope
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(PlatformError::Unsuccessful);
    }
    let response = envelope
        .get("response")
        .ok_or(PlatformError::Missing("response"))?;
    let token = response
        .get("token")
        .and_then(value_string)
        .ok_or(PlatformError::Missing("response.token"))?;
    let account_id = response
        .get("accountId")
        .and_then(value_string)
        .unwrap_or_default();
    Ok(ClaimedSession { account_id, token })
}
