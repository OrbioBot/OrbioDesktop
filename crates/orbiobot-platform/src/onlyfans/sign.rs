//! OnlyFans `sign` and `time` header generation.
//!
//! This is a direct port of `orbio-bot/internal/platform/ofsign`. The signing
//! rules are embedded so the app can work offline. A fixed test vector lives
//! in `fixtures/onlyfans/sign-vector.json`.

use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use sha1::{Digest, Sha1};

use crate::errors::PlatformError;

pub const RULES_JSON: &[u8] = include_bytes!("rules.json");
pub const RULES_VERSION: &str = "2026-12-17";
pub const RULES_SHA256: &str = "cd468c9baa80a228f8fd29038e85195d0f98f09247c4d3f52c02f46408ee053a";

#[derive(Debug, Clone, Deserialize)]
pub struct Rules {
    #[serde(default)]
    pub static_param: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub checksum_constant: i64,
    #[serde(default)]
    pub checksum_indexes: Vec<usize>,
    #[serde(default, rename = "app-token")]
    pub app_token: String,
}

static RULES: OnceLock<Rules> = OnceLock::new();

pub fn rules() -> &'static Rules {
    RULES.get_or_init(|| {
        serde_json::from_slice(RULES_JSON).expect("embedded OnlyFans rules.json is valid")
    })
}

pub fn app_token() -> &'static str {
    if rules().app_token.is_empty() {
        "33d57ade8c02dbc5a333db99ff9ae26a"
    } else {
        &rules().app_token
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    pub sign: String,
    pub time: String,
}

/// Sign a request for a fixed timestamp. Kept separate from [`sign`] so tests
/// can use the fixture vector.
pub fn sign_at(path: &str, auth_id: &str, timestamp: i64) -> Result<SignedHeaders, PlatformError> {
    if !path.starts_with('/') {
        return Err(PlatformError::InvalidPath);
    }
    let rules = rules();
    let time = timestamp.to_string();
    let payload = format!("{}\n{}\n{}\n{}", rules.static_param, time, path, auth_id);
    let mut hasher = Sha1::new();
    hasher.update(payload.as_bytes());
    let hash = hex::encode(hasher.finalize());

    let mut sum = rules.checksum_constant;
    for index in &rules.checksum_indexes {
        if let Some(byte) = hash.as_bytes().get(*index) {
            sum += i64::from(*byte);
        }
    }
    if sum < 0 {
        sum = -sum;
    }

    Ok(SignedHeaders {
        sign: format!("{}:{}:{:x}:{}", rules.prefix, hash, sum, rules.suffix),
        time,
    })
}

/// Sign a request for the current time.
pub fn sign(path: &str, auth_id: &str) -> Result<SignedHeaders, PlatformError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| PlatformError::InvalidSession)?
        .as_secs() as i64;
    sign_at(path, auth_id, timestamp)
}
