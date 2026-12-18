//! Local Fansly and OnlyFans simulator.
//!
//! This is a development-only tool. It serves the exact response shapes the
//! desktop clients expect, so the real HTTP clients, signing, snapshot builder
//! and dashboard upload can be tested without a creator account.
//!
//! Run it on 127.0.0.1:8099, then start the desktop app with:
//!
//! ```text
//! ORBIOBOT_FANSLY_BASE=http://127.0.0.1:8099 \
//! ORBIOBOT_ONLYFANS_BASE=http://127.0.0.1:8099 \
//! ORBIOBOT_API_BASE=http://127.0.0.1:8090/api/v1 \
//! cargo run -p orbiobot-desktop
//! ```
//!
//! Use these in the app:
//! - Fansly claim link: `https://fansly.com/managementsession/claim/mock`
//! - OnlyFans cURL: `curl 'https://onlyfans.com/api2/v2/users/me' -H 'cookie: mock' -H 'user-id: 12345'`
//!
//! `curl -X POST http://127.0.0.1:8099/__mock/expire` makes the platform
//! endpoints return 401 until `/__mock/reset` is called. That exercises the
//! reconnect path.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static EXPIRED: AtomicBool = AtomicBool::new(false);

fn main() {
    let port = std::env::args()
        .position(|arg| arg == "--port")
        .and_then(|index| std::env::args().nth(index + 1))
        .or_else(|| std::env::var("MOCK_PORT").ok())
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(8099);
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("[mock] could not bind 127.0.0.1:{port}: {error}");
            return;
        }
    };
    eprintln!("[mock] Fansly + OnlyFans simulator on http://127.0.0.1:{port}");
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                std::thread::spawn(move || handle(stream));
            }
            Err(error) => eprintln!("[mock] accept: {error}"),
        }
    }
}

fn handle(mut stream: TcpStream) {
    let mut buffer = [0u8; 8192];
    let read = match stream.read(&mut buffer) {
        Ok(read) => read,
        Err(_) => return,
    };
    let request = String::from_utf8_lossy(&buffer[..read]);
    let Some(line) = request.lines().next() else {
        return;
    };
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    eprintln!("[mock] {method} {path}");

    let (status, body) = route(method, path);
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "OK",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
}

fn route(method: &str, path: &str) -> (u16, String) {
    let path_only = path.split('?').next().unwrap_or(path);
    let query = path.split('?').nth(1).unwrap_or("");
    if method == "GET" && path_only == "/healthz" {
        return (200, r#"{"ok":true}"#.to_string());
    }
    if method == "POST" && path_only == "/__mock/expire" {
        EXPIRED.store(true, Ordering::SeqCst);
        return (200, r#"{"expired":true}"#.to_string());
    }
    if method == "POST" && path_only == "/__mock/reset" {
        EXPIRED.store(false, Ordering::SeqCst);
        return (200, r#"{"expired":false}"#.to_string());
    }
    if method == "GET" && path_only == "/__mock/status" {
        let expired = EXPIRED.load(Ordering::SeqCst);
        return (200, format!(r#"{{"expired":{expired}}}"#));
    }
    let expired = EXPIRED.load(Ordering::SeqCst);

    if method == "POST" && path_only.starts_with("/api/v1/management/managementsession/claim") {
        if expired {
            return (401, r#"{"success":false,"error":"expired"}"#.to_string());
        }
        return (
            200,
            r#"{"success":true,"response":{"accountId":"9001","token":"mock-fansly-session"}}"#
                .to_string(),
        );
    }
    if method == "GET" && path_only == "/api/v1/account/me" {
        if expired {
            return (401, r#"{"success":false}"#.to_string());
        }
        return (
            200,
            r#"{"success":true,"response":[{"id":"9001","username":"demo_creator","displayName":"Demo Creator","avatar":{"locations":[{"location":"https://example.invalid/avatar.png"}]}}]}"#
                .to_string(),
        );
    }
    if method == "GET" && path_only.starts_with("/api/v1/account/9001/followers") {
        if expired {
            return (401, r#"{"success":false}"#.to_string());
        }
        if query.contains("offset=0") || !query.contains("offset=") {
            return (
                200,
                r#"{"success":true,"response":[{"followerId":"1001"},{"followerId":"1002"},{"followerId":"1003"}]}"#
                    .to_string(),
            );
        }
        return (200, r#"{"success":true,"response":[]}"#.to_string());
    }
    if method == "GET" && path_only == "/api/v1/subscribers" {
        if expired {
            return (401, r#"{"success":false}"#.to_string());
        }
        let ends_at = now() + 30 * 86400;
        return (
            200,
            format!(
                r#"{{"success":true,"response":{{"subscriptions":[{{"subscriberId":"1001","subscriptionTierId":"42","endsAt":{ends_at},"status":3}},{{"subscriberId":"1002","subscriptionTierId":"42","endsAt":{ends_at},"status":3}}]}}}}"#
            ),
        );
    }
    if method == "GET" && path_only == "/api/v1/account" && query.contains("ids=9001") {
        if expired {
            return (401, r#"{"success":false}"#.to_string());
        }
        return (
            200,
            r#"{"success":true,"response":[{"subscriptionTiers":[{"id":"42","name":"VIP","price":1500,"isActive":true},{"id":"43","name":"Studio","price":2500,"isActive":true}]}]}"#
                .to_string(),
        );
    }
    if method == "GET" && path_only == "/api2/v2/users/me" {
        if expired {
            return (401, r#"{"error":"expired"}"#.to_string());
        }
        return (
            200,
            r#"{"id":12345,"username":"demo_creator_of","name":"Demo OF Creator","isPerformer":true,"isRealPerformer":true,"isPrivateRestriction":false}"#
                .to_string(),
        );
    }
    if method == "GET" && path_only == "/api2/v2/subscriptions/subscribers" {
        if expired {
            return (401, r#"{"error":"expired"}"#.to_string());
        }
        let expired_at = "2027-01-01T00:00:00Z";
        return (
            200,
            format!(
                r#"{{"list":[{{"id":2001,"username":"fan_one","subscribedOn":true,"subscribedOnData":{{"price":10.0,"expiredAt":"{expired_at}","subscribes":[{{"subscriberId":2001,"userId":12345}}]}}}},{{"id":2002,"username":"free_fan","subscribedOn":true,"subscribedOnData":{{"price":0.0,"expiredAt":"{expired_at}","subscribes":[{{"subscriberId":2002,"userId":12345}}]}}}}],"hasMore":false}}"#
            ),
        );
    }
    (404, r#"{"error":"not found"}"#.to_string())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}
