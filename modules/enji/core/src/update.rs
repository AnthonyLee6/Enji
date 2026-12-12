//! Checking GitHub releases for newer versions of Enji.

use serde_json::Value;
use std::{cmp::Ordering, time::Duration};

pub const GITHUB_REPO_URL: &str = "https://github.com/MCDFsteve/Enji";
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/MCDFsteve/Enji/releases/latest";
pub const GITHUB_RELEASES_LATEST_URL: &str =
    "https://github.com/MCDFsteve/Enji/releases/latest";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub url: String,
}

/// Fetch the latest GitHub release: prefers the JSON API (with release notes)
/// and falls back to following the `/releases/latest` redirect when rate-limited
/// or unreachable.
pub async fn fetch_latest(http: &crate::http::Client, current_version: &str) -> Result<Release, String> {
    let user_agent = format!("Enji/{current_version}");
    if let Some(release) = fetch_via_api(http, &user_agent).await {
        return Ok(release);
    }
    if let Some(release) = fetch_via_redirect(http, &user_agent).await {
        return Ok(release);
    }
    Err("检查更新失败，请稍后重试".to_string())
}

async fn fetch_via_api(http: &crate::http::Client, user_agent: &str) -> Option<Release> {
    let resp = http
        .get(GITHUB_RELEASES_API)
        .header("User-Agent", user_agent)
        .header("Accept", "application/vnd.github+json")
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let version = normalize_version(json["tag_name"].as_str()?);
    if parse_semver(&version).is_none() {
        return None;
    }
    let notes = json["body"].as_str().unwrap_or("").trim().to_string();
    let url = json["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|url| url.starts_with("https://"))
        .unwrap_or(GITHUB_RELEASES_LATEST_URL)
        .to_string();
    Some(Release { version, notes, url })
}

async fn fetch_via_redirect(http: &crate::http::Client, user_agent: &str) -> Option<Release> {
    let resp = http
        .get(GITHUB_RELEASES_LATEST_URL)
        .header("User-Agent", user_agent)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let final_url = resp.url().as_str().to_string();
    let version = parse_tag_from_url(&final_url)?;
    Some(Release {
        version,
        notes: String::new(),
        url: final_url,
    })
}

pub fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Extract a normalized semver tag from a GitHub release URL ending in `/tag/vX.Y.Z`.
pub fn parse_tag_from_url(url: &str) -> Option<String> {
    let (_, after_tag) = url.rsplit_once("/tag/")?;
    let segment = after_tag.split(['?', '#', '/']).next()?.trim();
    let version = normalize_version(segment);
    parse_semver(&version)?;
    Some(version)
}

#[derive(Debug, PartialEq, Eq)]
struct SemVer {
    core: Vec<u64>,
    pre: Vec<PreId>,
}

#[derive(Debug, PartialEq, Eq)]
enum PreId {
    Num(u64),
    Text(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
            // SemVer 2.0.0: numeric identifiers always have lower precedence than non-numeric.
            (PreId::Num(_), PreId::Text(_)) => Ordering::Less,
            (PreId::Text(_), PreId::Num(_)) => Ordering::Greater,
            (PreId::Text(a), PreId::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let normalized = normalize_version(raw);
    let without_build = normalized.split('+').next()?;
    let (core_str, pre_str) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    if core_str.is_empty() {
        return None;
    }
    let mut core = Vec::new();
    for part in core_str.split('.') {
        core.push(part.parse::<u64>().ok()?);
    }
    let mut pre = Vec::new();
    if let Some(pre_str) = pre_str {
        if pre_str.is_empty() {
            return None;
        }
        for part in pre_str.split('.') {
            if part.is_empty() {
                return None;
            }
            if part.bytes().all(|b| b.is_ascii_digit()) {
                pre.push(PreId::Num(part.parse::<u64>().ok()?));
            } else {
                pre.push(PreId::Text(part.to_string()));
            }
        }
    }
    Some(SemVer { core, pre })
}

fn cmp_semver(a: &SemVer, b: &SemVer) -> Ordering {
    let len = a.core.len().max(b.core.len());
    for i in 0..len {
        let av = *a.core.get(i).unwrap_or(&0);
        let bv = *b.core.get(i).unwrap_or(&0);
        match av.cmp(&bv) {
            Ordering::Equal => {}
            non_eq => return non_eq,
        }
    }
    match (a.pre.is_empty(), b.pre.is_empty()) {
        (true, true) => Ordering::Equal,
        // Stable release > pre-release of the same core version.
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (ai, bi) in a.pre.iter().zip(b.pre.iter()) {
                match ai.cmp(bi) {
                    Ordering::Equal => {}
                    non_eq => return non_eq,
                }
            }
            a.pre.len().cmp(&b.pre.len())
        }
    }
}

/// Returns `true` when `remote` is strictly newer than `current` under SemVer ordering.
pub fn is_newer(remote: &str, current: &str) -> bool {
    let (Some(r), Some(c)) = (parse_semver(remote), parse_semver(current)) else {
        return false;
    };
    cmp_semver(&r, &c) == Ordering::Greater
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_core_and_prerelease() {
        assert!(is_newer("0.4.1", "0.4.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.9", "0.4.0"));
        assert!(!is_newer("0.4", "0.4.0"));

        assert!(is_newer("0.4.0", "0.4.0-beta.1"));
        assert!(!is_newer("0.4.0-beta.1", "0.4.0"));
        assert!(is_newer("0.4.0-beta.2", "0.4.0-beta.1"));
        assert!(is_newer("0.4.0-beta.10", "0.4.0-beta.2"));
        assert!(is_newer("0.4.0-rc.1", "0.4.0-beta.9"));
        assert!(is_newer("0.4.0-alpha.1", "0.4.0-alpha"));
        assert!(!is_newer("0.4.0-beta.1+build1", "0.4.0-beta.1+build2"));
        assert!(!is_newer("nightly", "0.4.0"));
    }

    #[test]
    fn parses_tag_from_redirect_url() {
        assert_eq!(
            parse_tag_from_url("https://github.com/MCDFsteve/Enji/releases/tag/v0.4.1"),
            Some("0.4.1".into())
        );
        assert_eq!(
            parse_tag_from_url("https://github.com/MCDFsteve/Enji/releases/tag/V0.5.0-beta.1?ref=1"),
            Some("0.5.0-beta.1".into())
        );
        assert_eq!(
            parse_tag_from_url("https://github.com/MCDFsteve/Enji/releases"),
            None
        );
    }
}
