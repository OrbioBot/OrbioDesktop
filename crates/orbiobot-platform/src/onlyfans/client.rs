//! OnlyFans HTTP client built around a captured browser session.
//!
//! The desktop app parses a "Copy as cURL" command locally, validates it with
//! `/api2/v2/users/me`, and reads active subscribers. Every request is signed
//! with the embedded rules. The session never leaves the computer.

use std::sync::{Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::sign;
use super::{NormalizedFans, parse_me, parse_subscribers_page};
use crate::errors::PlatformError;
use crate::types::Account;

pub const BASE_URL: &str = "https://onlyfans.com";
const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const PAGE_SIZE: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OnlyFansSession {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub user_agent: String,
    #[serde(default)]
    pub x_bc: String,
    #[serde(default)]
    pub x_of_rev: String,
    #[serde(default)]
    pub cookie: String,
    #[serde(default)]
    pub app_token: String,
}

impl OnlyFansSession {
    /// Parse a Chrome, Edge, Firefox or Brave "Copy as cURL" command. The
    /// command must point at onlyfans.com and carry the cookie and user-id
    /// headers from a logged-in creator account.
    pub fn parse_curl(raw: &str) -> Result<Self, PlatformError> {
        let raw = raw.trim().replace(r"'\''", "'");
        if raw.is_empty() {
            return Err(PlatformError::InvalidClaim);
        }
        let header_re = header_regex();
        let mut session = Self {
            app_token: sign::app_token().to_string(),
            ..Default::default()
        };
        for capture in header_re.captures_iter(&raw) {
            let name = capture[1].trim().to_ascii_lowercase();
            let value = capture[2].trim().to_string();
            match name.as_str() {
                "cookie" => session.cookie = value,
                "user-agent" => session.user_agent = value,
                "user-id" => session.user_id = value,
                "x-bc" => session.x_bc = value,
                "x-of-rev" => session.x_of_rev = value,
                "app-token" => session.app_token = value,
                _ => {}
            }
        }
        if let Some(capture) = url_regex().captures(&raw)
            && !capture[1].contains("onlyfans.com")
        {
            return Err(PlatformError::InvalidClaim);
        }
        if session.cookie.is_empty() || session.user_id.is_empty() {
            return Err(PlatformError::InvalidClaim);
        }
        if session.app_token.is_empty() {
            session.app_token = sign::app_token().to_string();
        }
        Ok(session)
    }

    pub fn from_json(value: &str) -> Result<Self, PlatformError> {
        serde_json::from_str(value).map_err(|error| PlatformError::parse("onlyfans session", error))
    }

    pub fn to_json(&self) -> Result<String, PlatformError> {
        serde_json::to_string(self).map_err(|error| PlatformError::parse("onlyfans session", error))
    }
}

fn header_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|\s)-H\s+'([^:]+):\s*([^']*)'").expect("valid onlyfans header regex")
    })
}

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"curl(?:\.exe)?\s+'([^']+)'").expect("valid curl URL regex"))
}

pub struct OnlyFansClient {
    base_url: String,
    session: OnlyFansSession,
    agent: ureq::Agent,
    delay: Duration,
    last_request: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for OnlyFansClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnlyFansClient")
            .field("base_url", &self.base_url)
            .field("user_id", &self.session.user_id)
            .finish_non_exhaustive()
    }
}

impl OnlyFansClient {
    pub fn new(session: OnlyFansSession) -> Self {
        Self::with_base_url(session, BASE_URL)
    }

    pub fn with_base_url(session: OnlyFansSession, base_url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            session,
            agent: ureq::Agent::new_with_config(config),
            delay: Duration::from_millis(300),
            last_request: Mutex::new(None),
        }
    }

    pub fn session(&self) -> &OnlyFansSession {
        &self.session
    }

    /// Validate the session and return the creator account. Fan accounts are
    /// rejected by [`parse_me`].
    pub fn me(&self) -> Result<Account, PlatformError> {
        let body = self.get("/api2/v2/users/me")?;
        parse_me(&body)
    }

    /// Active subscribers, normalized into follows and paid subscriptions.
    pub fn active_subscribers(&self) -> Result<NormalizedFans, PlatformError> {
        let mut pages = Vec::new();
        let mut offset = 0usize;
        loop {
            let path = format!(
                "/api2/v2/subscriptions/subscribers?limit={PAGE_SIZE}&offset={offset}&format=infinite&type=active"
            );
            let body = self.get(&path)?;
            let page = parse_subscribers_page(&body)?;
            let count = page.list.len();
            let has_more = page.has_more;
            pages.push(page);
            if !has_more || count == 0 {
                break;
            }
            offset += count;
            sleep(Duration::from_millis(300));
        }
        let my_id = self
            .session
            .user_id
            .parse::<i64>()
            .map_err(|_| PlatformError::InvalidSession)?;
        Ok(super::normalize(&pages, my_id))
    }

    fn get(&self, path_with_query: &str) -> Result<Vec<u8>, PlatformError> {
        self.pace();
        let url = format!("{}{}", self.base_url, path_with_query);
        let signed = sign::sign(path_with_query, &self.session.user_id)?;
        let user_agent = if self.session.user_agent.is_empty() {
            DEFAULT_USER_AGENT
        } else {
            &self.session.user_agent
        };
        let app_token = if self.session.app_token.is_empty() {
            sign::app_token()
        } else {
            &self.session.app_token
        };

        let mut request = self
            .agent
            .get(&url)
            .header("accept", "application/json, text/plain, */*")
            .header("accept-language", "en-US,en;q=0.9")
            .header("referer", format!("{}/", self.base_url))
            .header("user-agent", user_agent)
            .header("app-token", app_token)
            .header("cookie", &self.session.cookie)
            .header("user-id", &self.session.user_id)
            .header("sign", &signed.sign)
            .header("time", &signed.time);
        if !self.session.x_bc.is_empty() {
            request = request.header("x-bc", &self.session.x_bc);
        }
        if !self.session.x_of_rev.is_empty() {
            request = request.header("x-of-rev", &self.session.x_of_rev);
        }

        let response = request
            .call()
            .map_err(|error| PlatformError::Network(error.to_string()))?;
        let status = response.status().as_u16();
        let mut response = response;
        let body = response
            .body_mut()
            .read_to_vec()
            .map_err(|error| PlatformError::Network(error.to_string()))?;
        match status {
            200 => Ok(body),
            401 | 403 => Err(PlatformError::InvalidSession),
            _ => Err(PlatformError::Http {
                status,
                body: String::from_utf8_lossy(&body).trim().to_string(),
            }),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    const CURL: &str = r#"curl 'https://onlyfans.com/api2/v2/users/me' \
  -H 'cookie: auth_id=abc; sess=xyz' \
  -H 'user-id: 12345' \
  -H 'user-agent: Mozilla/5.0' \
  -H 'x-bc: 999' \
  -H 'app-token: token-1'"#;

    #[test]
    fn parses_a_curl_command() {
        let session = OnlyFansSession::parse_curl(CURL).unwrap();
        assert_eq!(session.user_id, "12345");
        assert_eq!(session.cookie, "auth_id=abc; sess=xyz");
        assert_eq!(session.user_agent, "Mozilla/5.0");
        assert_eq!(session.x_bc, "999");
        assert_eq!(session.app_token, "token-1");
        assert!(session.x_of_rev.is_empty());
    }

    #[test]
    fn rejects_a_non_onlyfans_url() {
        let raw = CURL.replace("onlyfans.com", "example.com");
        assert!(OnlyFansSession::parse_curl(&raw).is_err());
    }

    #[test]
    fn rejects_missing_cookie_or_user_id() {
        let raw = CURL.replace("-H 'user-id: 12345'", "");
        assert!(OnlyFansSession::parse_curl(&raw).is_err());
    }

    fn read_request(stream: &mut std::net::TcpStream) -> (String, Vec<(String, String)>) {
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
        (line.trim().to_string(), headers)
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
    fn validates_the_account_and_reads_active_subscribers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (line, headers) = read_request(&mut stream);
            assert_eq!(line, "GET /api2/v2/users/me HTTP/1.1");
            assert_eq!(
                headers
                    .iter()
                    .find(|(key, _)| key == "user-id")
                    .map(|(_, v)| v.as_str()),
                Some("12345")
            );
            assert!(headers.iter().any(|(key, _)| key == "sign"));
            assert!(headers.iter().any(|(key, _)| key == "time"));
            respond(
                &mut stream,
                r#"{"id":12345,"username":"creator","name":"Creator","isPerformer":true}"#,
            );

            let (mut stream, _) = listener.accept().unwrap();
            let (line, _) = read_request(&mut stream);
            assert!(line.contains("/api2/v2/subscriptions/subscribers"));
            respond(
                &mut stream,
                r#"{"list":[{"id":2001,"username":"fan","subscribedOn":true,"subscribedOnData":{"price":10.0,"expiredAt":"2027-01-01T00:00:00Z","subscribes":[{"subscriberId":2001,"userId":12345}]}}],"hasMore":false}"#,
            );
        });

        let session = OnlyFansSession {
            user_id: "12345".into(),
            cookie: "auth_id=abc".into(),
            app_token: "token".into(),
            user_agent: "test".into(),
            ..Default::default()
        };
        let client = OnlyFansClient::with_base_url(session, format!("http://127.0.0.1:{port}"));
        let account = client.me().unwrap();
        assert_eq!(account.username, "creator");
        let fans = client.active_subscribers().unwrap();
        assert_eq!(fans.follows, vec!["2001"]);
        assert_eq!(fans.subscriptions.len(), 1);
        assert_eq!(fans.subscriptions[0].fan_platform_id, "2001");
        server.join().unwrap();
    }
}
