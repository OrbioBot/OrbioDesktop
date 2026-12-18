#![allow(dead_code)]

//! GitHub release version check.
//!
//! GitHub release version check. No download or install is performed.

use std::time::Duration;

use serde::Deserialize;

use crate::version;

pub const REPOSITORY: &str = "OrbioBot/OrbioDesktop";
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/OrbioBot/OrbioDesktop/releases/latest";

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub html_url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
    pub name: String,
    pub download_url: Option<String>,
}

pub struct FetchOutcome {
    pub update: Option<UpdateInfo>,
    pub etag: Option<String>,
    pub not_modified: bool,
}

/// Fetch the latest release. A 304 returns `not_modified` with the cached ETag
/// and no update. Network and rate-limit failures are returned as strings so
/// the caller can fail silently.
pub fn fetch_latest(
    current: &str,
    allow_prerelease: bool,
    etag: Option<&str>,
) -> Result<FetchOutcome, String> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(15)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("Orbiobot-Desktop/{current}"));
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request.call().map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let next_etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    if status == 304 {
        return Ok(FetchOutcome {
            update: None,
            etag: next_etag,
            not_modified: true,
        });
    }
    if status != 200 {
        return Err(format!("GitHub returned HTTP {status}"));
    }
    let body = response
        .body_mut()
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    let update =
        parse_release(&body, current, allow_prerelease).map_err(|error| error.to_string())?;
    Ok(FetchOutcome {
        update,
        etag: next_etag,
        not_modified: false,
    })
}

/// Return the newer release when one is available.
pub fn parse_release(
    body: &[u8],
    current: &str,
    allow_prerelease: bool,
) -> Result<Option<UpdateInfo>, serde_json::Error> {
    let release: Release = serde_json::from_slice(body)?;
    if release.draft || (release.prerelease && !allow_prerelease) {
        return Ok(None);
    }
    if !version::is_newer(current, &release.tag_name) {
        return Ok(None);
    }
    Ok(Some(UpdateInfo {
        version: release.tag_name.trim_start_matches('v').to_string(),
        url: release.html_url,
        name: release.name,
        download_url: pick_asset(&release.assets),
    }))
}

fn pick_asset(assets: &[ReleaseAsset]) -> Option<String> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let os_aliases: &[&str] = match os {
        "macos" => &["macos", "darwin", "osx"],
        "windows" => &["windows", "win"],
        _ => &["linux"],
    };
    let arch_aliases: &[&str] = match arch {
        "aarch64" => &["aarch64", "arm64"],
        "x86_64" => &["x86_64", "amd64", "x64"],
        _ => &[arch],
    };
    let matches_os = |name: &str| {
        let name = name.to_ascii_lowercase();
        os_aliases.iter().any(|alias| name.contains(alias))
    };
    let matches_arch = |name: &str| {
        let name = name.to_ascii_lowercase();
        arch_aliases.iter().any(|alias| name.contains(alias))
    };
    assets
        .iter()
        .find(|asset| matches_os(&asset.name) && matches_arch(&asset.name))
        .or_else(|| assets.iter().find(|asset| matches_os(&asset.name)))
        .map(|asset| asset.browser_download_url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = r#"{
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/OrbioBot/OrbioDesktop/releases/tag/v0.2.0",
        "name": "Orbiobot Desktop 0.2.0",
        "prerelease": false,
        "draft": false,
        "published_at": "2026-12-17T12:00:00Z",
        "assets": [
            {"name": "orbiobot-desktop-linux-x86_64.zip", "browser_download_url": "https://example.test/linux.zip"},
            {"name": "orbiobot-desktop-windows-x86_64.zip", "browser_download_url": "https://example.test/windows.zip"}
        ]
    }"#;

    #[test]
    fn newer_release_is_reported() {
        let update = parse_release(RELEASE.as_bytes(), "0.1.0", false)
            .unwrap()
            .unwrap();
        assert_eq!(update.version, "0.2.0");
        assert!(update.url.ends_with("/v0.2.0"));
    }

    #[test]
    fn picks_the_current_platform_asset() {
        let update = parse_release(RELEASE.as_bytes(), "0.1.0", false)
            .unwrap()
            .unwrap();
        let expected = if cfg!(target_os = "windows") {
            "https://example.test/windows.zip"
        } else {
            "https://example.test/linux.zip"
        };
        assert_eq!(update.download_url.as_deref(), Some(expected));
    }

    #[test]
    fn same_version_is_not_reported() {
        assert!(
            parse_release(RELEASE.as_bytes(), "0.2.0", false)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn prereleases_are_hidden_by_default() {
        let body = RELEASE.replace("\"prerelease\": false", "\"prerelease\": true");
        assert!(
            parse_release(body.as_bytes(), "0.1.0", false)
                .unwrap()
                .is_none()
        );
        assert!(
            parse_release(body.as_bytes(), "0.1.0", true)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn drafts_are_ignored() {
        let body = RELEASE.replace("\"draft\": false", "\"draft\": true");
        assert!(
            parse_release(body.as_bytes(), "0.1.0", false)
                .unwrap()
                .is_none()
        );
    }
}
