mod common;

use orbiobot_platform::onlyfans::sign;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize)]
struct Vector {
    path: String,
    auth_id: String,
    timestamp: i64,
    sign: String,
    time: String,
}

#[test]
fn onlyfans_signing_matches_the_pinned_vector() {
    let vector: Vector =
        serde_json::from_slice(&common::fixture("onlyfans/sign-vector.json")).unwrap();
    let headers = sign::sign_at(&vector.path, &vector.auth_id, vector.timestamp).unwrap();
    assert_eq!(headers.sign, vector.sign);
    assert_eq!(headers.time, vector.time);
}

#[test]
fn onlyfans_rules_hash_matches_the_checked_in_version() {
    let digest = Sha256::digest(sign::RULES_JSON);
    assert_eq!(hex::encode(digest), sign::RULES_SHA256);
}

#[test]
fn onlyfans_rules_and_app_token_are_available() {
    assert!(!sign::rules().static_param.is_empty());
    assert!(!sign::app_token().is_empty());
    assert!(!sign::RULES_VERSION.is_empty());
}

#[test]
fn onlyfans_signing_rejects_relative_paths() {
    assert!(sign::sign_at("api2/v2/users/me", "0", 1).is_err());
}
