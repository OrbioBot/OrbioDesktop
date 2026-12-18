mod common;

use orbiobot_platform::fansly;
use orbiobot_platform::types::{Account, Subscription, Tier};
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct Expected {
    account: Account,
    follows: Vec<String>,
    subscriptions: Vec<Subscription>,
    tiers: Vec<Tier>,
}

#[test]
fn fansly_fixtures_match_expected_normalization() {
    let expected: Expected =
        serde_json::from_slice(&common::fixture("fansly/expected.json")).unwrap();

    let account = fansly::parse_account(&common::fixture("fansly/account-me.json")).unwrap();
    let follows =
        fansly::parse_followers(&common::fixture("fansly/followers-page-1.json")).unwrap();
    let subscriptions =
        fansly::parse_subscribers(&common::fixture("fansly/subscribers-page-1.json")).unwrap();
    let tiers = fansly::parse_tiers(&common::fixture("fansly/tiers.json")).unwrap();

    assert_eq!(account, expected.account);
    assert_eq!(follows, expected.follows);
    assert_eq!(subscriptions, expected.subscriptions);
    assert_eq!(tiers, expected.tiers);
}

#[test]
fn fansly_account_accepts_object_shape() {
    let body = br#"{
        "success": true,
        "response": {
            "account": {
                "id": 1001,
                "username": "fixture_creator",
                "displayName": "Fixture Creator"
            }
        }
    }"#;
    let account = fansly::parse_account(body).unwrap();
    assert_eq!(account.platform_user_id, "1001");
    assert_eq!(account.username, "fixture_creator");
    assert_eq!(account.display_name, "Fixture Creator");
    assert_eq!(account.avatar_url, None);
}

#[test]
fn fansly_subscribers_normalize_milliseconds_and_statuses() {
    let subscriptions =
        fansly::parse_subscribers(&common::fixture("fansly/subscribers-page-1.json")).unwrap();

    assert_eq!(subscriptions.len(), 3);
    assert_eq!(subscriptions[0].ends_at, 1_769_000_000);
    assert_eq!(
        subscriptions[0].status,
        orbiobot_platform::SubscriptionStatus::Active
    );
    assert_eq!(
        subscriptions[1].status,
        orbiobot_platform::SubscriptionStatus::Lapsed
    );
    assert_eq!(
        subscriptions[2].status,
        orbiobot_platform::SubscriptionStatus::Expired
    );
}

#[test]
fn fansly_claim_parses_token() {
    let body = br#"{"success":true,"response":{"accountId":"1001","token":"session-token"}}"#;
    let claim = fansly::parse_claim(body).unwrap();
    assert_eq!(claim.account_id, "1001");
    assert_eq!(claim.token, "session-token");
}

#[test]
fn fansly_unsuccessful_response_is_an_error() {
    let body = br#"{"success":false,"response":[]}"#;
    assert!(fansly::parse_account(body).is_err());
}
