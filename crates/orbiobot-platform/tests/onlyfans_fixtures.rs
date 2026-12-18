mod common;

use orbiobot_platform::onlyfans;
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
fn onlyfans_fixtures_match_expected_normalization() {
    let expected: Expected =
        serde_json::from_slice(&common::fixture("onlyfans/expected.json")).unwrap();

    let account = onlyfans::parse_me(&common::fixture("onlyfans/me.json")).unwrap();
    let page_one =
        onlyfans::parse_subscribers_page(&common::fixture("onlyfans/subscribers-page-1.json"))
            .unwrap();
    let page_two =
        onlyfans::parse_subscribers_page(&common::fixture("onlyfans/subscribers-page-2.json"))
            .unwrap();
    let fans = onlyfans::normalize(&[page_one, page_two], 3001);

    assert_eq!(account, expected.account);
    assert_eq!(fans.follows, expected.follows);
    assert_eq!(fans.subscriptions, expected.subscriptions);
    assert!(expected.tiers.is_empty());
}

#[test]
fn onlyfans_rejects_fan_accounts() {
    let body = br#"{"id":3002,"username":"fan","isPerformer":false,"isRealPerformer":false}"#;
    assert_eq!(
        onlyfans::parse_me(body),
        Err(orbiobot_platform::PlatformError::NotCreator)
    );
}

#[test]
fn onlyfans_free_follow_is_not_a_subscription() {
    let page =
        onlyfans::parse_subscribers_page(&common::fixture("onlyfans/subscribers-page-1.json"))
            .unwrap();
    let fans = onlyfans::normalize(&[page], 3001);
    assert!(fans.follows.contains(&"4002".to_string()));
    assert!(
        !fans
            .subscriptions
            .iter()
            .any(|subscription| subscription.fan_platform_id == "4002")
    );
}

#[test]
fn onlyfans_unsubscribed_entries_are_skipped() {
    let page =
        onlyfans::parse_subscribers_page(&common::fixture("onlyfans/subscribers-page-1.json"))
            .unwrap();
    let fans = onlyfans::normalize(&[page], 3001);
    assert!(!fans.follows.contains(&"4003".to_string()));
}
