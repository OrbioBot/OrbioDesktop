//! Fansly HTTP client.
//!
//! The desktop app claims a Management Session locally, then reads the
//! creator's account, followers, subscribers and tiers. Pacing is simple: one
//! request at a time with a small fixed gap and a Retry-After-aware backoff on
//! 429. The hosted sticky proxy and Postgres budget are intentionally absent.

use std::collections::HashSet;
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::json;
use url::Url;

use super::{parse_account, parse_claim, parse_followers, parse_subscribers, parse_tiers};
use crate::errors::PlatformError;
use crate::types::{Account, ClaimedSession, Subscription, Tier};

pub const BASE_URL: &str = "https://apiv3.fansly.com";
const USER_AGENT: &str = "Orbiobot-Desktop/1.0";
const PAGE_SIZE: usize = 100;

pub struct FanslyClient {
    base_url: String,
    token: Option<String>,
    agent: ureq::Agent,
    delay: Duration,
    last_request: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for FanslyClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FanslyClient")
            .field("base_url", &self.base_url)
            .field("has_token", &self.token.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for FanslyClient {
    fn default() -> Self {
        Self::new()
    }
}

impl FanslyClient {
    pub fn new() -> Self {
        Self::with_base_url(BASE_URL)
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            token: None,
            agent: ureq::Agent::new_with_config(config),
            delay: Duration::from_millis(200),
            last_request: Mutex::new(None),
        }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    pub fn set_token(&mut self, token: impl Into<String>) {
        self.token = Some(token.into());
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    /// Exchange the link or token from Fansly Management Sessions for a durable
    /// read-only session. The claim is single-use.
    pub fn claim_management_session(&self, claim: &str) -> Result<ClaimedSession, PlatformError> {
        let token = normalize_claim(claim)?;
        self.pace();
        let url = format!(
            "{}/api/v1/management/managementsession/claim?ngsw-bypass=true",
            self.base_url
        );
        let mut attempt = 0;
        loop {
            let response = self
                .agent
                .post(&url)
                .header("Content-Type", "application/json")
                .header("User-Agent", USER_AGENT)
                .send_json(json!({ "token": token }))
                .map_err(|error| PlatformError::Network(error.to_string()))?;
            let status = response.status().as_u16();
            let mut response = response;
            let body = response
                .body_mut()
                .read_to_vec()
                .map_err(|error| PlatformError::Network(error.to_string()))?;
            if status == 200 {
                return parse_claim(&body);
            }
            if status == 429 && attempt == 0 {
                attempt += 1;
                sleep(retry_after(&response).unwrap_or(Duration::from_secs(10)));
                continue;
            }
            return Err(http_error(status, body));
        }
    }

    /// The creator account behind the current token.
    pub fn account(&self) -> Result<Account, PlatformError> {
        let body = self.get("/api/v1/account/me?ngsw-bypass=true")?;
        parse_account(&body)
    }

    /// Every fan who follows this creator. Pages until a short page.
    pub fn followers(&self, creator_id: &str) -> Result<Vec<String>, PlatformError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut offset = 0usize;
        loop {
            let path = format!(
                "/api/v1/account/{creator_id}/followers?limit={PAGE_SIZE}&offset={offset}&ngsw-bypass=true"
            );
            let body = self.get(&path)?;
            let page = parse_followers(&body)?;
            let count = page.len();
            for id in page {
                if seen.insert(id.clone()) {
                    out.push(id);
                }
            }
            if count < PAGE_SIZE {
                break;
            }
            offset += count;
            sleep(Duration::from_millis(50));
        }
        Ok(out)
    }

    /// Active and lapsed subscribers. The endpoint is scoped to the token, not
    /// to a creator ID, which is why the caller is the logged-in creator.
    pub fn subscribers(&self) -> Result<Vec<Subscription>, PlatformError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut offset = 0usize;
        loop {
            let path = format!(
                "/api/v1/subscribers?status=3,4&limit={PAGE_SIZE}&offset={offset}&ngsw-bypass=true"
            );
            let body = self.get(&path)?;
            let page = parse_subscribers(&body)?;
            let count = page.len();
            for subscription in page {
                if seen.insert(subscription.fan_platform_id.clone()) {
                    out.push(subscription);
                }
            }
            if count < PAGE_SIZE {
                break;
            }
            offset += count;
            sleep(Duration::from_millis(50));
        }
        Ok(out)
    }

    /// The creator's subscription tier catalog.
    pub fn tiers(&self, creator_id: &str) -> Result<Vec<Tier>, PlatformError> {
        let path = format!("/api/v1/account?ids={creator_id}&ngsw-bypass=true");
        let body = self.get(&path)?;
        parse_tiers(&body)
    }

    fn get(&self, path: &str) -> Result<Vec<u8>, PlatformError> {
        let token = self.token.as_ref().ok_or(PlatformError::InvalidSession)?;
        let url = format!("{}{}", self.base_url, path);
        let mut attempt = 0;
        loop {
            self.pace();
            let response = self
                .agent
                .get(&url)
                .header("Authorization", token.as_str())
                .header("User-Agent", USER_AGENT)
                .call()
                .map_err(|error| PlatformError::Network(error.to_string()))?;
            let status = response.status().as_u16();
            let mut response = response;
            let body = response
                .body_mut()
                .read_to_vec()
                .map_err(|error| PlatformError::Network(error.to_string()))?;
            match status {
                200 => return Ok(body),
                401 | 403 => return Err(PlatformError::InvalidSession),
                429 if attempt == 0 => {
                    attempt += 1;
                    sleep(retry_after(&response).unwrap_or(Duration::from_secs(10)));
                }
                429 => return Err(PlatformError::RateLimited),
                _ => return Err(http_error(status, body)),
            }
        }
    }

    fn pace(&self) {
        let mut last = self
            .last_request
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(previous) = *last {
            let gap = previous.elapsed();
            if gap < self.delay {
                sleep(self.delay - gap);
            }
        }
        *last = Some(Instant::now());
    }
}

fn retry_after(response: &ureq::http::Response<ureq::Body>) -> Option<Duration> {
    let value = response.headers().get("retry-after")?.to_str().ok()?;
    let seconds = value.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(seconds.min(60)))
}

fn http_error(status: u16, body: Vec<u8>) -> PlatformError {
    let body = String::from_utf8_lossy(&body).trim().to_string();
    let body = if body.chars().count() > 240 {
        format!("{}...", body.chars().take(240).collect::<String>())
    } else {
        body
    };
    PlatformError::Http { status, body }
}

/// Accept the raw claim token or the full link copied from Management Sessions.
pub fn normalize_claim(raw: &str) -> Result<String, PlatformError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(PlatformError::InvalidClaim);
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        let url = Url::parse(raw).map_err(|_| PlatformError::InvalidClaim)?;
        for (key, value) in url.query_pairs() {
            if key == "token" && !value.is_empty() {
                return Ok(value.into_owned());
            }
        }
        let last = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty())
            .ok_or(PlatformError::InvalidClaim)?;
        return Ok(last.to_string());
    }
    if raw.contains('/') {
        let last = raw.rsplit('/').next().unwrap_or(raw);
        if last.is_empty() {
            return Err(PlatformError::InvalidClaim);
        }
        return Ok(last.to_string());
    }
    Ok(raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn read_request(stream: &mut std::net::TcpStream) -> (String, Vec<(String, String)>, Vec<u8>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            if header == "\r\n" || header.is_empty() {
                break;
            }
            if let Some((key, value)) = header.split_once(':') {
                headers.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
            }
        }
        let len = headers
            .iter()
            .find(|(key, _)| key == "content-length")
            .and_then(|(_, value)| value.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        (line.trim().to_string(), headers, body)
    }

    fn respond(stream: &mut std::net::TcpStream, body: &str) {
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    }

    #[test]
    fn normalizes_claim_links_and_tokens() {
        assert_eq!(
            normalize_claim("https://fansly.com/creator/management?token=abc123").unwrap(),
            "abc123"
        );
        assert_eq!(
            normalize_claim("https://fansly.com/managementsession/claim/token123").unwrap(),
            "token123"
        );
        assert_eq!(normalize_claim("  bare-token  ").unwrap(), "bare-token");
        assert!(normalize_claim("").is_err());
    }

    #[test]
    fn claims_and_reads_a_page_of_followers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (line, headers, body) = read_request(&mut stream);
            assert!(line.starts_with("POST /api/v1/management/managementsession/claim"));
            assert_eq!(
                headers
                    .iter()
                    .find(|(key, _)| key == "content-type")
                    .map(|(_, value)| value.as_str()),
                Some("application/json")
            );
            assert!(String::from_utf8_lossy(&body).contains("claim-token"));
            respond(
                &mut stream,
                r#"{"success":true,"response":{"accountId":"creator-1","token":"session-1"}}"#,
            );

            let (mut stream, _) = listener.accept().unwrap();
            let (line, headers, _) = read_request(&mut stream);
            assert!(line.contains("GET /api/v1/account/creator-1/followers"));
            assert_eq!(
                headers
                    .iter()
                    .find(|(key, _)| key == "authorization")
                    .map(|(_, value)| value.as_str()),
                Some("session-1")
            );
            respond(
                &mut stream,
                r#"{"success":true,"response":[{"followerId":"1001"},{"followerId":"1002"}]}"#,
            );
        });

        let client = FanslyClient::with_base_url(format!("http://127.0.0.1:{port}"));
        let claim = client.claim_management_session("claim-token").unwrap();
        assert_eq!(claim.token, "session-1");
        let client = client.with_token(claim.token);
        let followers = client.followers("creator-1").unwrap();
        assert_eq!(followers, vec!["1001", "1002"]);
        server.join().unwrap();
    }
}
