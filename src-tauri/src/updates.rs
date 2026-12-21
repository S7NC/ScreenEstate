//! Manual, read-only checks for a published stable GitHub release.
use crate::{fail, net, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    time::{Duration, Instant},
};

const RELEASE_API: &str = "https://api.github.com/repos/S7NC/ScreenEstate/releases/latest";
const USER_AGENT: &str = concat!("ScreenEstate/", env!("CARGO_PKG_VERSION"));
const JSON_LIMIT: usize = 256 * 1024;
pub(crate) const ERROR: &str = "Update check unavailable; try again later";

#[derive(Debug, Serialize)]
pub struct UpdateCheck {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

pub(crate) fn check() -> Result<UpdateCheck> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let url = net::https_url(RELEASE_API).map_err(|_| fail(ERROR))?;
    // This client pins public DNS answers, disables proxies, and never redirects.
    let client = net::pinned_client(&url).map_err(|_| fail(ERROR))?;
    let timeout = deadline.saturating_duration_since(Instant::now());
    if timeout.is_zero() {
        return Err(fail(ERROR));
    }
    let mut response = client
        .get(url)
        .timeout(timeout)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .map_err(|_| fail(ERROR))?;
    let status = response.status().as_u16();
    let body = if status == 200 {
        let length = response.content_length();
        read_body(&mut response, length, deadline)?
    } else {
        Vec::new()
    };
    if Instant::now() >= deadline {
        return Err(fail(ERROR));
    }
    outcome(env!("CARGO_PKG_VERSION"), status, &body)
}

fn read_body(mut reader: impl Read, length: Option<u64>, deadline: Instant) -> Result<Vec<u8>> {
    if length.is_some_and(|n| n > JSON_LIMIT as u64) || Instant::now() >= deadline {
        return Err(fail(ERROR));
    }
    let mut body = Vec::new();
    reader
        .by_ref()
        .take(JSON_LIMIT as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| fail(ERROR))?;
    if body.len() > JSON_LIMIT || Instant::now() >= deadline {
        return Err(fail(ERROR));
    }
    Ok(body)
}

fn outcome(current_version: &str, status: u16, body: &[u8]) -> Result<UpdateCheck> {
    let mut result = UpdateCheck {
        current_version: current_version.to_owned(),
        latest_version: None,
        release_url: None,
        update_available: false,
    };
    if status == 404 {
        return Ok(result);
    }
    if status != 200 || body.len() > JSON_LIMIT {
        return Err(fail(ERROR));
    }
    let release: Release = serde_json::from_slice(body).map_err(|_| fail(ERROR))?;
    let latest = release
        .tag_name
        .strip_prefix('v')
        .and_then(|tag| Version::parse(tag).ok())
        .ok_or_else(|| fail(ERROR))?;
    if release.draft || release.prerelease || !latest.pre.is_empty() {
        return Err(fail(ERROR));
    }
    let current = Version::parse(current_version).map_err(|_| fail(ERROR))?;
    // SemVer precedence ignores build metadata, unlike Version's total ordering.
    result.update_available = latest.cmp_precedence(&current).is_gt();
    result.latest_version = Some(latest.to_string());
    result.release_url = Some(format!(
        "https://github.com/S7NC/ScreenEstate/releases/tag/{}",
        release.tag_name
    ));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{self, Cursor};

    fn release(tag: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "html_url": "https://untrusted.invalid/arbitrary"
        }))
        .unwrap()
    }

    #[test]
    fn dto_has_exact_snake_case_contract_and_canonical_release_url() {
        let result = outcome("0.3.0", 200, &release("v0.4.0")).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "current_version": "0.3.0",
                "latest_version": "0.4.0",
                "release_url": "https://github.com/S7NC/ScreenEstate/releases/tag/v0.4.0",
                "update_available": true
            })
        );
        assert_eq!(
            USER_AGENT,
            format!("ScreenEstate/{}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn not_found_means_no_published_release_without_parsing_error_body() {
        let result = outcome("0.3.0", 404, b"not JSON").unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "current_version": "0.3.0",
                "latest_version": null,
                "release_url": null,
                "update_available": false
            })
        );
    }

    #[test]
    fn other_statuses_including_redirects_return_only_safe_error() {
        for status in [201, 204, 301, 302, 303, 307, 308, 401, 403, 429, 500, 503] {
            assert_eq!(
                outcome("0.3.0", status, b"private upstream details")
                    .unwrap_err()
                    .to_string(),
                ERROR,
                "{status}"
            );
        }
    }

    #[test]
    fn semver_ordering_handles_newer_equal_older_and_current_prereleases() {
        for (current, tag, available) in [
            ("0.3.0", "v0.4.0", true),
            ("0.9.0", "v0.10.0", true),
            ("0.3.0", "v1.0.0", true),
            ("0.3.0", "v0.3.0", false),
            ("0.3.0", "v0.2.9", false),
            ("1.0.0", "v0.99.99", false),
            ("1.0.0-rc.1", "v1.0.0", true),
        ] {
            let result = outcome(current, 200, &release(tag)).unwrap();
            assert_eq!(result.update_available, available, "{current} vs {tag}");
            assert_eq!(result.latest_version.as_deref(), tag.strip_prefix('v'));
            assert!(result.release_url.unwrap().ends_with(tag));
        }
    }

    #[test]
    fn build_metadata_does_not_affect_precedence_but_is_preserved_in_tag() {
        for (current, tag, available) in [
            ("1.0.0", "v1.0.0+build.2", false),
            ("1.0.0+build.1", "v1.0.0+build.2", false),
            ("1.0.0+build.2", "v1.0.0+build.1", false),
            ("1.0.0+build.2", "v1.0.0", false),
            ("1.0.0+build.9", "v1.0.1+build.1", true),
            ("1.0.1+build.1", "v1.0.0+build.9", false),
        ] {
            let result = outcome(current, 200, &release(tag)).unwrap();
            assert_eq!(result.update_available, available, "{current} vs {tag}");
            assert_eq!(result.current_version, current);
            assert_eq!(result.latest_version.as_deref(), tag.strip_prefix('v'));
            assert!(result.release_url.unwrap().ends_with(tag));
        }
    }

    #[test]
    fn malformed_tags_drafts_and_prereleases_are_rejected() {
        for tag in [
            "",
            "0.4.0",
            "V0.4.0",
            "vv0.4.0",
            "v0.4",
            "v01.4.0",
            "v0.4.0 ",
            " v0.4.0",
            "v0.4.0/path",
            "v0.4.0?query",
            "v0.4.0#fragment",
            "v0.4.0%2fpath",
            "v0.4.0-rc.1",
            "v0.4.0-rc.1+build.1",
        ] {
            assert_eq!(
                outcome("0.3.0", 200, &release(tag))
                    .unwrap_err()
                    .to_string(),
                ERROR,
                "{tag}"
            );
        }
        for (draft, prerelease) in [(true, false), (false, true), (true, true)] {
            let body = serde_json::to_vec(&json!({
                "tag_name": "v0.4.0", "draft": draft, "prerelease": prerelease
            }))
            .unwrap();
            assert_eq!(outcome("0.3.0", 200, &body).unwrap_err().to_string(), ERROR);
        }
        assert!(outcome("not a version", 200, &release("v0.4.0")).is_err());
    }

    #[test]
    fn invalid_json_missing_wrong_type_or_duplicate_fields_are_rejected() {
        for body in [
            "not JSON",
            "[]",
            "null",
            "{}",
            r#"{"tag_name":"v0.4.0","draft":false}"#,
            r#"{"tag_name":"v0.4.0","prerelease":false}"#,
            r#"{"tag_name":4,"draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v0.4.0","draft":"false","prerelease":false}"#,
            r#"{"tag_name":"v0.4.0","draft":false,"prerelease":null}"#,
            r#"{"tag_name":"v0.4.0","tag_name":"v0.5.0","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v0.4.0","draft":true,"draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v0.4.0","draft":false,"prerelease":false} {}"#,
        ] {
            assert_eq!(
                outcome("0.3.0", 200, body.as_bytes())
                    .unwrap_err()
                    .to_string(),
                ERROR,
                "{body}"
            );
        }
    }

    #[test]
    fn body_limit_accepts_exact_bound_and_rejects_advertised_or_streamed_overflow() {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut body = release("v0.4.0");
        body.resize(JSON_LIMIT, b' ');
        for length in [None, Some(JSON_LIMIT as u64)] {
            let bytes = read_body(body.as_slice(), length, deadline).unwrap();
            assert!(outcome("0.3.0", 200, &bytes).unwrap().update_available);
        }
        body.push(b' ');
        assert!(outcome("0.3.0", 200, &body).is_err());
        for length in [None, Some(JSON_LIMIT as u64)] {
            let mut reader = Cursor::new(vec![b' '; JSON_LIMIT * 2]);
            assert_eq!(
                read_body(&mut reader, length, deadline)
                    .unwrap_err()
                    .to_string(),
                ERROR
            );
            assert_eq!(reader.position(), JSON_LIMIT as u64 + 1);
        }
        let mut reader = Cursor::new(body);
        assert!(read_body(&mut reader, Some(JSON_LIMIT as u64 + 1), deadline).is_err());
        assert_eq!(reader.position(), 0);
    }

    #[test]
    fn expired_deadlines_and_body_read_errors_return_only_safe_error() {
        let mut reader = Cursor::new(release("v0.4.0"));
        assert_eq!(
            read_body(&mut reader, None, Instant::now() - Duration::from_secs(1))
                .unwrap_err()
                .to_string(),
            ERROR
        );
        assert_eq!(reader.position(), 0);

        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("private transport details"))
            }
        }
        assert_eq!(
            read_body(Broken, None, Instant::now() + Duration::from_secs(10))
                .unwrap_err()
                .to_string(),
            ERROR
        );
    }
}
