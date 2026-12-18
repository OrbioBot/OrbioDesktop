use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::identity::{DeviceIdentity, new_nonce, signature_payload};
use crate::{ClientError, SyncRequest, SyncResponse};

#[derive(Debug, Clone, Deserialize)]
pub struct ConnectionInfo {
    pub platform: String,
    #[serde(default)]
    pub creator_platform_id: Option<String>,
    #[serde(default)]
    pub creator_username: Option<String>,
    #[serde(default)]
    pub sync_enabled: bool,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub last_sync_at: i64,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConnectionStatus {
    #[serde(flatten)]
    pub info: ConnectionInfo,
    #[serde(default)]
    pub follows: i64,
    #[serde(default)]
    pub subscriptions: i64,
    #[serde(default)]
    pub tiers: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClaimResponse {
    pub device_id: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub creator_platform_id: Option<String>,
    #[serde(default)]
    pub creator_username: Option<String>,
    #[serde(default)]
    pub connections: Vec<ConnectionInfo>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StatusResponse {
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub paired_at: i64,
    #[serde(default)]
    pub last_seen_at: i64,
    #[serde(default)]
    pub last_sync_at: i64,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub server_time: i64,
    #[serde(default)]
    pub next_sync_after: i64,
    #[serde(default)]
    pub connections: Vec<ConnectionStatus>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HeartbeatResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub server_time: i64,
    #[serde(default)]
    pub next_sync_after: i64,
}

#[derive(Debug, Deserialize, Default)]
struct ApiErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Serialize)]
struct ClaimRequest<'a> {
    code: &'a str,
    public_key: String,
    name: &'a str,
    os: &'a str,
    app_version: &'a str,
}

#[derive(Debug, Serialize)]
struct HeartbeatRequest<'a> {
    app_version: &'a str,
    os: &'a str,
}

#[derive(Debug, Serialize)]
struct UnlinkRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    platform: Option<&'a str>,
}

struct SignedRequest {
    url: String,
    device_id: String,
    timestamp: String,
    nonce: String,
    signature: String,
}

/// Blocking API client for one paired computer.
///
/// The client never stores the account email and never logs request bodies.
/// The caller owns the device identity and stores its secret in the OS
/// keychain.
pub struct DeviceClient {
    api_base: String,
    device_id: Option<String>,
    identity: DeviceIdentity,
    agent: ureq::Agent,
}

impl std::fmt::Debug for DeviceClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceClient")
            .field("api_base", &self.api_base)
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl DeviceClient {
    pub fn new(
        api_base: impl Into<String>,
        identity: DeviceIdentity,
        device_id: Option<String>,
    ) -> Result<Self, ClientError> {
        let api_base = api_base.into().trim().trim_end_matches('/').to_string();
        validate_base_url(&api_base)?;
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            api_base,
            device_id,
            identity,
            agent: ureq::Agent::new_with_config(config),
        })
    }

    pub fn api_base(&self) -> &str {
        &self.api_base
    }

    pub fn device_id(&self) -> Option<&str> {
        self.device_id.as_deref()
    }

    pub fn set_device_id(&mut self, device_id: Option<String>) {
        self.device_id = device_id;
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    /// Exchange a one-time dashboard code for a device ID. Calling this again
    /// with the same identity and a code for the other platform keeps the same
    /// device and adds a connection.
    pub fn claim(
        &mut self,
        code: &str,
        name: &str,
        os: &str,
        app_version: &str,
    ) -> Result<ClaimResponse, ClientError> {
        let url = self.url("/devices/claim");
        let body = ClaimRequest {
            code,
            public_key: self.identity.public_key_base64(),
            name,
            os,
            app_version,
        };
        let response = self
            .agent
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send_json(&body)
            .map_err(transport)?;
        let claim: ClaimResponse = decode(response)?;
        self.device_id = Some(claim.device_id.clone());
        Ok(claim)
    }

    pub fn status(&self) -> Result<StatusResponse, ClientError> {
        let signed = self.sign("GET", "/device/status", b"")?;
        let response = self
            .agent
            .get(&signed.url)
            .header("X-Orbiobot-Device", &signed.device_id)
            .header("X-Orbiobot-Timestamp", &signed.timestamp)
            .header("X-Orbiobot-Nonce", &signed.nonce)
            .header("X-Orbiobot-Signature", &signed.signature)
            .header("Accept", "application/json")
            .call()
            .map_err(transport)?;
        decode(response)
    }

    pub fn heartbeat(&self, app_version: &str, os: &str) -> Result<HeartbeatResponse, ClientError> {
        let body = serde_json::to_vec(&HeartbeatRequest { app_version, os })
            .map_err(|error| ClientError::Decode(error.to_string()))?;
        let signed = self.sign("POST", "/device/heartbeat", &body)?;
        let response = self
            .agent
            .post(&signed.url)
            .header("X-Orbiobot-Device", &signed.device_id)
            .header("X-Orbiobot-Timestamp", &signed.timestamp)
            .header("X-Orbiobot-Nonce", &signed.nonce)
            .header("X-Orbiobot-Signature", &signed.signature)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(&body[..])
            .map_err(transport)?;
        decode(response)
    }

    /// Upload one gzipped snapshot. The signature covers the compressed bytes,
    /// so the server verifies it before decompressing or parsing anything.
    pub fn sync(&self, request: &SyncRequest) -> Result<SyncResponse, ClientError> {
        let raw =
            serde_json::to_vec(request).map_err(|error| ClientError::Decode(error.to_string()))?;
        let compressed = gzip(&raw)?;
        let signed = self.sign("POST", "/device/sync", &compressed)?;
        let response = self
            .agent
            .post(&signed.url)
            .header("X-Orbiobot-Device", &signed.device_id)
            .header("X-Orbiobot-Timestamp", &signed.timestamp)
            .header("X-Orbiobot-Nonce", &signed.nonce)
            .header("X-Orbiobot-Signature", &signed.signature)
            .header("Content-Type", "application/json")
            .header("Content-Encoding", "gzip")
            .header("Accept", "application/json")
            .send(&compressed[..])
            .map_err(transport)?;
        decode(response)
    }

    /// Upload a snapshot with bounded retries for transient transport errors.
    pub fn sync_with_retry(&self, request: &SyncRequest) -> Result<SyncResponse, ClientError> {
        let mut delay = std::time::Duration::from_secs(1);
        for attempt in 0..3 {
            match self.sync(request) {
                Ok(response) => return Ok(response),
                Err(ClientError::Transport(_)) if attempt < 2 => {
                    std::thread::sleep(delay);
                    delay *= 2;
                }
                Err(error) => return Err(error),
            }
        }
        Err(ClientError::Transport("sync failed".into()))
    }

    /// Remove one platform connection, or the whole computer when platform is
    /// `None`. Existing fan rows are kept.
    pub fn unlink(&self, platform: Option<&str>) -> Result<(), ClientError> {
        let body = serde_json::to_vec(&UnlinkRequest { platform })
            .map_err(|error| ClientError::Decode(error.to_string()))?;
        let signed = self.sign("POST", "/device/unlink", &body)?;
        let response = self
            .agent
            .post(&signed.url)
            .header("X-Orbiobot-Device", &signed.device_id)
            .header("X-Orbiobot-Timestamp", &signed.timestamp)
            .header("X-Orbiobot-Nonce", &signed.nonce)
            .header("X-Orbiobot-Signature", &signed.signature)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(&body[..])
            .map_err(transport)?;
        ensure_empty(response)
    }

    fn sign(&self, method: &str, path: &str, body: &[u8]) -> Result<SignedRequest, ClientError> {
        let device_id = self.device_id.clone().ok_or(ClientError::NotPaired)?;
        let url = self.url(path);
        let parsed = Url::parse(&url).map_err(|error| ClientError::Config(error.to_string()))?;
        let request_path = parsed.path().to_string();
        let timestamp = unix_now().to_string();
        let nonce = new_nonce();
        let payload = signature_payload(method, &request_path, &timestamp, &nonce, body);
        let signature = self.identity.sign(&payload);
        Ok(SignedRequest {
            url,
            device_id,
            timestamp,
            nonce,
            signature,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.api_base, path)
    }
}

fn validate_base_url(value: &str) -> Result<(), ClientError> {
    let parsed = Url::parse(value).map_err(|error| ClientError::Config(error.to_string()))?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(parsed.host_str()) && cfg!(debug_assertions) => Ok(()),
        "http" => Err(ClientError::Config(
            "the API URL must use HTTPS outside local development".into(),
        )),
        _ => Err(ClientError::Config("the API URL must use HTTPS".into())),
    }
}

fn is_loopback(host: Option<&str>) -> bool {
    matches!(host, Some("localhost") | Some("127.0.0.1") | Some("::1"))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn gzip(data: &[u8]) -> Result<Vec<u8>, ClientError> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(data)
        .map_err(|error| ClientError::Decode(error.to_string()))?;
    encoder
        .finish()
        .map_err(|error| ClientError::Decode(error.to_string()))
}

fn transport(error: ureq::Error) -> ClientError {
    ClientError::Transport(error.to_string())
}

fn decode<T: DeserializeOwned>(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<T, ClientError> {
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        let api: ApiErrorBody = serde_json::from_str(&body).unwrap_or_default();
        let code = if api.error.is_empty() {
            "request_failed".to_string()
        } else {
            api.error
        };
        let message = if api.message.is_empty() {
            format!("HTTP {status}")
        } else {
            api.message
        };
        return Err(ClientError::Api {
            status,
            code,
            message,
        });
    }
    response
        .body_mut()
        .read_json::<T>()
        .map_err(|error| ClientError::Decode(error.to_string()))
}

fn ensure_empty(mut response: ureq::http::Response<ureq::Body>) -> Result<(), ClientError> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(());
    }
    let body = response.body_mut().read_to_string().unwrap_or_default();
    let api: ApiErrorBody = serde_json::from_str(&body).unwrap_or_default();
    Err(ClientError::Api {
        status,
        code: if api.error.is_empty() {
            "request_failed".to_string()
        } else {
            api.error
        },
        message: if api.message.is_empty() {
            format!("HTTP {status}")
        } else {
            api.message
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::verify_signature;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;
    use std::thread;

    fn read_request(stream: &mut std::net::TcpStream) -> (String, Vec<(String, String)>, Vec<u8>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" || line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
            }
        }
        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .and_then(|(_, value)| value.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body).unwrap();
        (request_line.trim().to_string(), headers, body)
    }

    fn respond(stream: &mut std::net::TcpStream, body: &str) {
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    }

    fn header<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .unwrap_or_default()
    }

    #[test]
    fn status_is_signed_over_the_real_path() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let identity = DeviceIdentity::generate();
        let public = identity.public_key_base64();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (line, headers, body) = read_request(&mut stream);
            assert_eq!(line, "GET /api/v1/device/status HTTP/1.1");
            assert_eq!(header(&headers, "x-orbiobot-device"), "device-1");
            let timestamp = header(&headers, "x-orbiobot-timestamp");
            let nonce = header(&headers, "x-orbiobot-nonce");
            let signature = header(&headers, "x-orbiobot-signature");
            let payload =
                signature_payload("GET", "/api/v1/device/status", timestamp, nonce, &body);
            assert!(verify_signature(&public, signature, &payload));
            respond(
                &mut stream,
                r#"{"device_id":"device-1","name":"Test","connections":[]}"#,
            );
        });

        let client = DeviceClient::new(
            format!("http://127.0.0.1:{port}/api/v1"),
            identity,
            Some("device-1".into()),
        )
        .unwrap();
        let status = client.status().unwrap();
        assert_eq!(status.device_id, "device-1");
        server.join().unwrap();
    }

    #[test]
    fn sync_is_gzipped_and_signed_over_compressed_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let identity = DeviceIdentity::generate();
        let public = identity.public_key_base64();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (line, headers, body) = read_request(&mut stream);
            assert_eq!(line, "POST /api/v1/device/sync HTTP/1.1");
            assert_eq!(header(&headers, "content-encoding"), "gzip");
            let timestamp = header(&headers, "x-orbiobot-timestamp");
            let nonce = header(&headers, "x-orbiobot-nonce");
            let signature = header(&headers, "x-orbiobot-signature");
            let payload = signature_payload("POST", "/api/v1/device/sync", timestamp, nonce, &body);
            assert!(verify_signature(&public, signature, &payload));

            let mut decoder = flate2::read::GzDecoder::new(&body[..]);
            let mut raw = Vec::new();
            decoder.read_to_end(&mut raw).unwrap();
            let request: SyncRequest = serde_json::from_slice(&raw).unwrap();
            assert_eq!(request.schema, 1);
            respond(
                &mut stream,
                r#"{"accepted":true,"snapshot_id":"01J8Z00000000000000000000A","follows":1,"subscriptions":1,"tiers":0,"server_time":1,"next_sync_after":2,"role_sync_queued":true}"#,
            );
        });

        let client = DeviceClient::new(
            format!("http://127.0.0.1:{port}/api/v1"),
            identity,
            Some("device-1".into()),
        )
        .unwrap();
        let request = test_snapshot();
        let response = client.sync(&request).unwrap();
        assert!(response.accepted);
        server.join().unwrap();
    }

    fn test_snapshot() -> SyncRequest {
        use orbiobot_platform::types::{Account, Platform, Subscription, SubscriptionStatus};
        let account = Account {
            platform: Platform::Fansly,
            platform_user_id: "123".into(),
            username: "creator".into(),
            display_name: "Creator".into(),
            avatar_url: None,
            live_only: false,
        };
        SyncRequest::new(
            "01J8Z00000000000000000000A",
            &account,
            crate::Capabilities {
                followers: true,
                subscribers: true,
                tiers: false,
            },
            1,
            vec!["1001".into()],
            vec![Subscription {
                fan_platform_id: "1001".into(),
                status: SubscriptionStatus::Active,
                ends_at: 2,
                platform_tier_id: None,
            }],
            vec![],
        )
    }
}
