//! A bounded release request shared by manual and scheduled checks. No downloads.

use semver::Version;
use serde::Deserialize;

const LATEST_API: &str = "https://api.github.com/repos/Ethan-decoy/Try/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/Ethan-decoy/Try/releases/tag/";
const LATEST_RELEASE: &str = "https://github.com/Ethan-decoy/Try/releases/latest";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    tag: String,
}

impl Release {
    pub(crate) fn tag(&self) -> &str {
        &self.tag
    }

    pub fn from_tag(tag: &str) -> Result<Self, CheckError> {
        let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
            .map_err(|_| CheckError::InvalidResponse)?;
        Ok(Self {
            version,
            tag: tag.to_owned(),
        })
    }

    pub(crate) fn outcome_for(self, installed: &Version) -> CheckOutcome {
        if self.version.cmp_precedence(installed).is_gt() {
            CheckOutcome::Available(self)
        } else {
            CheckOutcome::UpToDate
        }
    }

    pub fn page_url(&self) -> String {
        // The tag has passed semver validation. Never open an API-supplied URL.
        format!("{RELEASES_PAGE}{}", self.tag)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    NoPublicRelease,
    UpToDate,
    Available(Release),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckError {
    Network,
    RateLimited,
    InvalidResponse,
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Network => "release request failed",
            Self::RateLimited => "release request rate limited",
            Self::InvalidResponse => "invalid release response",
        })
    }
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

pub fn check() -> Result<CheckOutcome, CheckError> {
    check_stable(env!("CARGO_PKG_VERSION"), transport::get, latest_redirect)
}

fn latest_redirect() -> Result<Option<String>, CheckError> {
    crate::update_transport::redirect_location(LATEST_RELEASE).map_err(|_| CheckError::Network)
}

fn check_stable(
    current: &str,
    fetch: impl FnOnce(&str) -> Result<(u16, Vec<u8>), CheckError>,
    latest: impl FnOnce() -> Result<Option<String>, CheckError>,
) -> Result<CheckOutcome, CheckError> {
    let installed = Version::parse(current).map_err(|_| CheckError::InvalidResponse)?;
    let (status, body) = fetch(LATEST_API)?;
    log::debug!(target: "try::updates", "event=release_response source=api status={status}");
    let release = match status {
        200 => api_release(&body)?,
        404 => None,
        403 | 429 => {
            log::info!(target: "try::updates", "event=api_rate_limited fallback=latest_stable");
            let location = latest().map_err(|_| CheckError::RateLimited)?;
            redirected_release(location.as_deref())?
        }
        408 | 500..=599 => return Err(CheckError::Network),
        _ => return Err(CheckError::InvalidResponse),
    };
    Ok(release.map_or(CheckOutcome::NoPublicRelease, |release| {
        release.outcome_for(&installed)
    }))
}

fn api_release(body: &[u8]) -> Result<Option<Release>, CheckError> {
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(CheckError::InvalidResponse);
    }
    let release: ApiRelease =
        serde_json::from_slice(body).map_err(|_| CheckError::InvalidResponse)?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let release = Release::from_tag(&release.tag_name)?;
    Ok(release.version.pre.is_empty().then_some(release))
}

fn redirected_release(location: Option<&str>) -> Result<Option<Release>, CheckError> {
    let Some(location) = location else {
        return Ok(None);
    };
    if matches!(
        location,
        "https://github.com/Ethan-decoy/Try/releases" | "/Ethan-decoy/Try/releases"
    ) {
        return Ok(None);
    }
    let tag = location
        .strip_prefix(RELEASES_PAGE)
        .or_else(|| location.strip_prefix("/Ethan-decoy/Try/releases/tag/"))
        .ok_or(CheckError::RateLimited)?;
    let release = Release::from_tag(tag).map_err(|_| CheckError::RateLimited)?;
    if !release.version.pre.is_empty() {
        return Err(CheckError::RateLimited);
    }
    Ok(Some(release))
}

mod transport {
    use super::CheckError;
    pub(super) fn get(url: &str) -> Result<(u16, Vec<u8>), CheckError> {
        crate::update_transport::get(url).map_err(|error| match error {
            crate::update_transport::Error::TooLarge => CheckError::InvalidResponse,
            _ => CheckError::Network,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, prerelease: bool) -> serde_json::Value {
        json!({"tag_name": tag, "prerelease": prerelease, "draft": false})
    }

    fn check_response(current: &str, status: u16, body: &[u8]) -> Result<CheckOutcome, CheckError> {
        check_stable(
            current,
            |url| {
                assert_eq!(
                    url,
                    "https://api.github.com/repos/Ethan-decoy/Try/releases/latest"
                );
                Ok((status, body.to_vec()))
            },
            || panic!("unexpected fallback"),
        )
    }

    #[test]
    fn stable_client_uses_github_latest_and_semver_precedence() {
        let latest = json!({
            "tag_name": "v1.10.0", "prerelease": false, "draft": false,
            "html_url": "https://example.org/other",
            "assets": [{"browser_download_url": "https://example.org/file"}]
        });
        let body = serde_json::to_vec(&latest).unwrap();
        let Ok(CheckOutcome::Available(available)) = check_response("1.9.0", 200, &body) else {
            panic!("expected update");
        };
        assert_eq!(
            available.page_url(),
            "https://github.com/Ethan-decoy/Try/releases/tag/v1.10.0"
        );
        for installed in ["1.10.0", "1.10.0+local", "1.11.0"] {
            assert_eq!(
                check_response(installed, 200, &body),
                Ok(CheckOutcome::UpToDate)
            );
        }
        let rebuilt = serde_json::to_vec(&release("v1.10.0+new", false)).unwrap();
        assert_eq!(
            check_response("1.10.0", 200, &rebuilt),
            Ok(CheckOutcome::UpToDate)
        );
    }

    #[test]
    fn stable_client_offers_only_published_stable_updates() {
        for value in [
            json!({"tag_name": "v3.0.0", "draft": true, "prerelease": false}),
            release("v2.0.0", true),
            release("v2.0.0-rc.1", false),
        ] {
            assert_eq!(
                check_response("1.0.0", 200, &serde_json::to_vec(&value).unwrap()),
                Ok(CheckOutcome::NoPublicRelease)
            );
        }
        assert_eq!(
            check_response("1.0.0", 404, b""),
            Ok(CheckOutcome::NoPublicRelease)
        );
    }

    #[test]
    fn stable_rate_limit_uses_only_this_repositorys_latest_release() {
        let available = Ok(CheckOutcome::Available(
            Release::from_tag("v1.1.0").unwrap(),
        ));
        for (location, expected) in [
            (
                Some("https://github.com/Ethan-decoy/Try/releases/tag/v1.1.0"),
                available.clone(),
            ),
            (Some("/Ethan-decoy/Try/releases/tag/v1.1.0"), available),
            (
                Some("/Ethan-decoy/Try/releases/tag/v1.0.0"),
                Ok(CheckOutcome::UpToDate),
            ),
            (
                Some("/Ethan-decoy/Try/releases"),
                Ok(CheckOutcome::NoPublicRelease),
            ),
            (None, Ok(CheckOutcome::NoPublicRelease)),
            (
                Some("/Ethan-decoy/Try/releases/tag/v2.0.0-rc.1"),
                Err(CheckError::RateLimited),
            ),
            (
                Some("https://example.org/releases/tag/v2.0.0"),
                Err(CheckError::RateLimited),
            ),
        ] {
            assert_eq!(
                check_stable(
                    "1.0.0",
                    |url| {
                        assert_eq!(url, LATEST_API);
                        Ok((429, Vec::new()))
                    },
                    || Ok(location.map(str::to_owned))
                ),
                expected
            );
        }
    }

    #[test]
    fn invalid_latest_or_network_errors_do_not_report_up_to_date() {
        for body in [
            b"not json".as_slice(),
            b"{}",
            b"[]",
            br#"{"tag_name":"v1.1.0"}"#,
        ] {
            assert_eq!(
                check_response("1.0.0", 200, body),
                Err(CheckError::InvalidResponse)
            );
        }
        for tag in [
            "latest",
            "https://example.org",
            "v1.0.0/../../",
            "1.0.0?next=x",
        ] {
            let body = serde_json::to_vec(&release(tag, false)).unwrap();
            assert_eq!(
                check_response("1.0.0", 200, &body),
                Err(CheckError::InvalidResponse)
            );
        }
        assert_eq!(
            check_response("1.0.0", 200, &vec![b' '; MAX_RESPONSE_BYTES + 1]),
            Err(CheckError::InvalidResponse)
        );
        assert_eq!(check_response("1.0.0", 503, b""), Err(CheckError::Network));
        assert_eq!(
            check_response("1.0.0", 401, b""),
            Err(CheckError::InvalidResponse)
        );
        assert_eq!(
            check_stable(
                "1.0.0",
                |_| Err(CheckError::Network),
                || panic!("unexpected fallback")
            ),
            Err(CheckError::Network)
        );
        assert_eq!(
            check_stable("1.0.0", |_| Ok((403, vec![])), || Err(CheckError::Network)),
            Err(CheckError::RateLimited)
        );
    }

    #[test]
    #[ignore = "calls the public GitHub API; run explicitly with network access"]
    fn live_release_check() {
        println!("{:?}", check().expect("GitHub release request failed"));
    }

    #[test]
    #[ignore = "calls GitHub's public latest-release redirect; run explicitly with network access"]
    fn live_rate_limited_api_fallback() {
        let result = check_stable(
            env!("CARGO_PKG_VERSION"),
            |_| Ok((403, vec![])),
            latest_redirect,
        );
        println!(
            "{:?}",
            result.expect("GitHub latest-release redirect failed")
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn native_https_transport_handles_failed_handshake_without_panicking() {
        use std::net::TcpListener;

        // A real TCP connection reaches the selected TLS connector. Closing it
        // during the handshake must report a network error, not a missing-provider panic.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..500 {
                match listener.accept() {
                    Ok((connection, _)) => {
                        drop(connection);
                        return;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => panic!("Cannot accept the test connection: {error}"),
                }
            }
            panic!("Native HTTPS transport did not connect to the local test server");
        });
        let result =
            crate::update_transport::probe_native_tls_handshake(&format!("https://{address}/"))
                .map_err(|_| CheckError::Network);
        server.join().unwrap();
        assert_eq!(result, Err(CheckError::Network));
    }
}
