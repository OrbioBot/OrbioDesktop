#![allow(dead_code)]

//! Version comparison for the GitHub release check.

use std::cmp::Ordering;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Compare two loose semantic versions. A leading `v`, build metadata and
/// different segment counts are tolerated. A release sorts above a prerelease
/// with the same core version.
pub fn compare_versions(current: &str, latest: &str) -> Ordering {
    let (current_core, current_pre) = parse(current);
    let (latest_core, latest_pre) = parse(latest);

    let length = current_core.len().max(latest_core.len());
    for index in 0..length {
        let left = current_core.get(index).copied().unwrap_or(0);
        let right = latest_core.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => {}
            other => return other,
        }
    }

    match (current_pre, latest_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => left.cmp(&right),
    }
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    compare_versions(current, latest) == Ordering::Less
}

fn parse(version: &str) -> (Vec<u64>, Option<String>) {
    let version = version.trim().trim_start_matches('v');
    let version = version.split('+').next().unwrap_or(version);
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (version, None),
    };
    let parts = core
        .split('.')
        .map(|part| part.parse::<u64>().unwrap_or(0))
        .collect();
    (parts, pre)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_patch_and_minor_versions() {
        assert!(is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("1.10.0", "1.9.0"));
    }

    #[test]
    fn equal_versions_are_not_newer() {
        assert!(!is_newer("1.2.3", "v1.2.3"));
        assert!(!is_newer("1.2.3", "1.2.3+build.4"));
    }

    #[test]
    fn release_sorts_above_prerelease() {
        assert!(is_newer("1.0.0-beta.1", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0-beta.1"));
    }
}
