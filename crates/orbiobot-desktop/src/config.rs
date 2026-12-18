#![allow(dead_code)]

//! Non-secret desktop configuration.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_API_BASE: &str = "https://orbiobot.xyz/api/v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub api_base_url: String,
    pub device_id: Option<String>,
    pub start_at_login: bool,
    pub sync_interval_minutes: u32,
    pub check_for_updates: bool,
    pub notify_on_failure: bool,
    #[serde(default)]
    pub fansly_username: Option<String>,
    #[serde(default)]
    pub onlyfans_username: Option<String>,
    #[serde(default)]
    pub fansly_last_error: Option<String>,
    #[serde(default)]
    pub onlyfans_last_error: Option<String>,
    #[serde(default)]
    pub update_etag: Option<String>,
    #[serde(default)]
    pub ignored_update_version: Option<String>,
    #[serde(default)]
    pub dismissed_update_version: Option<String>,
    #[serde(default)]
    pub last_notified_version: Option<String>,
    #[serde(default)]
    pub last_update_check: i64,
    #[serde(default)]
    pub window_x: i32,
    #[serde(default)]
    pub window_y: i32,
    #[serde(default)]
    pub window_width: u32,
    #[serde(default)]
    pub window_height: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_base_url: DEFAULT_API_BASE.to_string(),
            device_id: None,
            start_at_login: true,
            sync_interval_minutes: 15,
            check_for_updates: true,
            notify_on_failure: true,
            fansly_username: None,
            onlyfans_username: None,
            fansly_last_error: None,
            onlyfans_last_error: None,
            update_etag: None,
            ignored_update_version: None,
            dismissed_update_version: None,
            last_notified_version: None,
            last_update_check: 0,
            window_x: 0,
            window_y: 0,
            window_width: 0,
            window_height: 0,
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        let url = self.api_base_url.trim();
        if url.starts_with("https://") {
            return Ok(());
        }
        if cfg!(debug_assertions)
            && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
        {
            return Ok(());
        }
        Err("the API URL must use HTTPS")
    }

    pub fn interval_minutes(&self) -> u32 {
        self.sync_interval_minutes.clamp(5, 60)
    }
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("orbiobot-desktop")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn log_dir() -> PathBuf {
    config_dir().join("logs")
}

pub fn load() -> AppConfig {
    let path = config_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return AppConfig::default();
    };
    let Ok(mut config) = serde_json::from_str::<AppConfig>(&raw) else {
        return AppConfig::default();
    };
    if config.validate().is_err() {
        return AppConfig::default();
    }
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("ORBIOBOT_API_BASE") {
        let candidate = AppConfig {
            api_base_url: url.trim().to_string(),
            ..config.clone()
        };
        if candidate.validate().is_ok() {
            config.api_base_url = candidate.api_base_url;
        }
    }
    config
}

pub fn save(config: &AppConfig) -> std::io::Result<()> {
    config
        .validate()
        .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))?;
    std::fs::create_dir_all(config_dir())?;
    let raw = serde_json::to_string_pretty(config)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    std::fs::write(config_path(), raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_use_https_and_fifteen_minutes() {
        let config = AppConfig::default();
        assert_eq!(config.api_base_url, DEFAULT_API_BASE);
        assert_eq!(config.interval_minutes(), 15);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn rejects_plain_http_outside_debug_localhost() {
        let config = AppConfig {
            api_base_url: "http://example.com/api/v1".to_string(),
            ..Default::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn clamps_the_sync_interval() {
        let low = AppConfig {
            sync_interval_minutes: 1,
            ..Default::default()
        };
        assert_eq!(low.interval_minutes(), 5);

        let high = AppConfig {
            sync_interval_minutes: 500,
            ..Default::default()
        };
        assert_eq!(high.interval_minutes(), 60);
    }
}
