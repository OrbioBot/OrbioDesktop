use serde::{Deserialize, Serialize};

/// A supported creator platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Fansly,
    OnlyFans,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fansly => "fansly",
            Self::OnlyFans => "onlyfans",
        }
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A creator account as returned by the platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub platform: Platform,
    pub platform_user_id: String,
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    /// OnlyFans marks private-feed profiles as live-only.
    pub live_only: bool,
}

/// A creator-side subscription or follow relationship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubscriptionStatus {
    Active,
    Lapsed,
    Expired,
}

/// One subscriber entry normalized for the sync contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub fan_platform_id: String,
    pub status: SubscriptionStatus,
    pub ends_at: i64,
    pub platform_tier_id: Option<String>,
}

/// One subscription tier in the creator's catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tier {
    pub platform_tier_id: String,
    pub name: String,
    pub price_cents: i64,
    pub is_active: bool,
}

/// The result of claiming a Fansly Management Session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimedSession {
    pub account_id: String,
    pub token: String,
}
