use std::time::Duration;

use serde::Deserialize;

use crate::models::UpdateInfo;

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/Carlos-matos-cmd/nucleodti-terminal-rs/releases/latest";

#[derive(Debug, Deserialize)]
struct GithubReleaseResponse {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    published_at: Option<String>,
    draft: Option<bool>,
    prerelease: Option<bool>,
}

/// Checks GitHub Releases API asynchronously in background.
/// Fails silently (returns `None`) on offline/network/404/rate-limit errors so startup never stalls.
pub async fn check_latest_release(current_version: &str) -> Option<UpdateInfo> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent(format!("NucleoDTI-Terminal/{}", current_version))
        .build()
        .ok()?;

    let response = client
        .get(GITHUB_LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;

    if !response.status().is_success() {
        return None;
    }

    let release: GithubReleaseResponse = response.json().await.ok()?;
    if release.draft.unwrap_or(false) || release.prerelease.unwrap_or(false) {
        return None;
    }

    let latest_clean = normalize_version(&release.tag_name);
    let current_clean = normalize_version(current_version);

    if !is_newer_version(&current_clean, &latest_clean) {
        return None;
    }

    Some(UpdateInfo {
        current_version: current_clean,
        latest_version: latest_clean.clone(),
        tag_name: release.tag_name.clone(),
        release_name: release
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("NucleoDTI Terminal {}", release.tag_name)),
        body: release
            .body
            .unwrap_or_else(|| "Nova versao disponivel para download no GitHub.".to_string()),
        html_url: release.html_url,
        published_at: release.published_at,
    })
}

pub fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    let Some(cand) = parse_semver(candidate) else {
        return false;
    };

    if cand.0 != cur.0 {
        return cand.0 > cur.0;
    }
    if cand.1 != cur.1 {
        return cand.1 > cur.1;
    }
    if cand.2 != cur.2 {
        return cand.2 > cur.2;
    }

    // Same major.minor.patch: stable release is newer than a prerelease
    cur.3 && !cand.3
}

/// Returns (major, minor, patch, is_prerelease)
fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let cleaned = normalize_version(raw);
    let (core, is_pre) = match cleaned.split_once('-') {
        Some((left, _)) => (left, true),
        None => (cleaned.as_str(), false),
    };
    let core = core.split_once('+').map(|(l, _)| l).unwrap_or(core);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, is_pre))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("v0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.3.0", "0.2.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1"));
    }
}
