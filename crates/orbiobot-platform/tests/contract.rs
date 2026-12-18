mod common;

use orbiobot_platform::sync::{Capabilities, SyncRequest, SyncResponse};
use orbiobot_platform::types::Platform;
use serde_json::Value;

#[test]
fn example_sync_request_parses_and_round_trips() {
    let raw = common::fixture("sync-request-example.json");
    let request: SyncRequest = serde_json::from_slice(&raw).unwrap();

    assert_eq!(request.schema, 1);
    assert_eq!(request.platform, Platform::Fansly);
    assert_eq!(request.creator.platform_user_id, "1001");
    assert_eq!(request.follows, vec!["2001", "2002"]);

    let encoded = serde_json::to_vec(&request).unwrap();
    let decoded: SyncRequest = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(request, decoded);
}

#[test]
fn sync_capabilities_are_explicit() {
    let capabilities = Capabilities {
        followers: true,
        subscribers: true,
        tiers: false,
    };
    let encoded = serde_json::to_value(capabilities).unwrap();
    assert_eq!(encoded["tiers"], false);
}

#[test]
fn sync_response_shape_is_stable() {
    let response = SyncResponse {
        accepted: true,
        snapshot_id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
        follows: 2,
        subscriptions: 1,
        tiers: 1,
        server_time: 1_766_000_001,
        next_sync_after: 1_766_000_901,
        role_sync_queued: true,
    };
    let encoded = serde_json::to_value(&response).unwrap();
    assert_eq!(encoded["accepted"], true);
    assert_eq!(encoded["role_sync_queued"], true);
    assert_eq!(encoded["follows"], 2);
}

#[test]
fn schema_documents_are_valid_json() {
    for path in [
        "contracts/desktop-sync-v1.json",
        "contracts/desktop-sync-response-v1.json",
    ] {
        let raw = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(path),
        )
        .unwrap();
        let schema: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(
            schema["$schema"],
            Value::String("https://json-schema.org/draft/2020-12/schema".to_string())
        );
        assert!(schema["properties"].is_object());
    }
}
